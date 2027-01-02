// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/browser_relay_host.ts - the omp 19 Chrome browser relay, shipped by LUCID.
//
// omp 19 drives the user's own Chrome through an extension plus a PER-USER native-messaging host named
// `sh.omp.browser`: Chrome starts the host on demand, the host serves the relay on a loopback port the OS
// assigns, and nothing listens on a fixed shared port. The host also starts the sessions of omp's Chrome side
// panel, as `<the launcher's own command> --mode rpc`. omp writes a launcher that runs plain omp, so those
// sessions would skip LUCID's security gate (ADR-0724). LUCID's launcher runs `lucid_acp.ts browser-relay
// native-host` instead: the fail-closed preflight, then omp's host in that process, which starts every panel
// session back through `lucid_acp.ts --mode rpc`, gated like `lucid acp`. So this module owns three things:
//   1. status: is the host registered, does its launcher run LUCID's gated launcher, which extension ids it admits;
//   2. install: run LUCID's bundled omp (`browser-relay install`: extension files, registration, omp's sync stamp),
//      then point the launcher at the gated launcher; or, when the extension folder is not writable (an
//      admin-provisioned, read-only folder: the extension id is derived from the folder path), register the host
//      for that folder's id without writing the folder;
//   3. auto: the `browserRelay: "auto"` policy registers at engine start, and a host the user already installed is
//      repaired at engine start when omp's own version sync (or a LUCID update) changed its launcher.
//
// Everything that touches the machine (registry, files, child processes, the omp path) arrives through
// RelayHostDeps so the decisions are unit-tested without a registry. The launcher and manifest formats mirror
// omp's native-host-manifest.ts; the tests compare them to omp's own writer so a format change fails a test.
// omp's own modules are deliberately NOT imported here: the engine must not pull the agent into its bundle.

import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { mkdir, open, readdir, realpath, rename, rm, stat, writeFile } from "node:fs/promises";
import path, { type PlatformPath } from "node:path";
import type { BrowserRelayPolicy } from "./managed_config.ts";
import { system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { lucidStart } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)
import { bunIsolation } from "./omp_bin.ts"; // ADR-0838
import { mustOwn } from "./engine_owners.ts"; // the Rust engine may own the host (group browser-relay)

/** The native messaging host name omp registers with Chrome and the extension connects to. */
export const RELAY_HOST_NAME = "sh.omp.browser";
/** Where Chrome looks the host up on Windows (per user, so no elevation); its default value is the manifest path. */
export const RELAY_REG_KEY = `HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\${RELAY_HOST_NAME}`;
const MANIFEST_FILE = `${RELAY_HOST_NAME}.json`;
const HOST_ARGS = ["browser-relay", "native-host"] as const;
const SUPPORTED: readonly NodeJS.Platform[] = ["win32", "darwin", "linux"];

const REG_TIMEOUT_MS = 15_000;
/** What a late child has to tidy up after it was asked to end. */
const TERM_GRACE_MS = 1_000;
/** A manifest, a launcher or the install registry is far smaller. */
const READ_MAX = 1024 * 1024;
const INSTALL_TIMEOUT_MS = 60_000;
/** Loading the extension into Chrome can restart Chrome, which takes longer. */
const INSTALL_CHROME_TIMEOUT_MS = 120_000;

export interface RunResult { exitCode: number | null; stdout: string; stderr: string; timedOut: boolean }

/** The machine, as this module sees it. */
export interface RelayHostDeps {
  platform: NodeJS.Platform;
  home: string;
  env: Readonly<Record<string, string | undefined>>;
  /** LUCID's own omp (the resolver's proven binary). */
  ompBin: () => string;
  /** LUCID's gated launcher, the argv the host launcher runs before `browser-relay native-host`: LUCID's bun and
   *  `harness/launcher/lucid_acp.ts`, both absolute (Chrome starts the host with the user's PATH, where LUCID's
   *  bun is not). Null when either cannot be found. */
  hostCommand: () => string[] | null;
  /** This install runs beside an installed LUCID and is removed by deleting its folder (the packaged Rust app,
   *  LUCID_JOB_TASK_OWNER). The host is one per user and would name this install's files, so such an install registers
   *  none, repairs none and offers no install: the status is `unsupported` with `note`. */
  beside?: boolean;
  /** Run argv to completion with a deadline. Never throws. */
  run: (argv: string[], timeoutMs: number) => Promise<RunResult>;
  readText: (file: string) => Promise<string | null>;
  exists: (file: string) => Promise<boolean>;
  realpath: (p: string) => Promise<string>;
  readDir: (dir: string) => Promise<string[]>;
  pidAlive: (pid: number) => boolean;
  /** Can a file be created in `dir` (created if absent)? */
  canWrite: (dir: string) => Promise<boolean>;
  /** Write a file atomically, creating its folder. */
  writeFile: (file: string, text: string, mode?: number) => Promise<void>;
  /** Delete a file; a file that is already gone is not an error. */
  removeFile: (file: string) => Promise<void>;
}

export type RelayHostState = "unsupported" | "unregistered" | "needs-repair" | "ready";

export interface RelayHostStatus {
  supported: boolean;
  platform: NodeJS.Platform;
  hostName: string;
  /** HKCU key present on Windows; a manifest file in a Chromium browser's folder elsewhere. */
  registered: boolean;
  manifestPath: string | null;
  launcherPath: string | null;
  /** The argv the launcher runs before `browser-relay native-host`; null when there is no readable launcher. */
  launcherTarget: string[] | null;
  /** Whether that argv is exactly LUCID's gated launcher; null when there is no launcher to judge. */
  launcherGated: boolean | null;
  /** Extension ids the manifest admits (what Chrome actually enforces). */
  allowedExtensionIds: string[];
  extensionDir: string;
  /** The id Chrome derives from `extensionDir` when it is loaded unpacked. */
  extensionId: string;
  extensionIdAllowed: boolean;
  /** `extensionDir` holds an extension (manifest.json is there). */
  extensionInstalled: boolean;
  /** Relay endpoints of live hosts (`http://127.0.0.1:<OS-assigned port>`). */
  endpoints: string[];
  policy: BrowserRelayPolicy;
  state: RelayHostState;
  /** With `unsupported`: the sentence to show instead of the platform's. */
  note?: string;
  /** One plain sentence per thing wrong; empty when ready. */
  problems: string[];
}

export interface RelayInstallResult {
  ok: boolean;
  /** "omp": omp's own installer ran. "host-only": the folder was not writable, only the host was registered. */
  how: "omp" | "host-only" | null;
  /** One line a toast can show. */
  message: string;
  /** The tail of omp's output, for the log. */
  detail?: string;
  extensionDir: string;
  extensionId: string;
  status: RelayHostStatus;
}

/** Why an install was not attempted (policy off, bad folder, unsupported platform). */
export class RelayInstallRefused extends Error {
  constructor(message: string) { super(message); this.name = "RelayInstallRefused"; }
}

// ── Pure helpers ────────────────────────────────────────────────────────────────────────────────

/** The path flavor of the machine being described, so a Windows path is handled as one on any host. */
const pathFor = (platform: NodeJS.Platform): PlatformPath => (platform === "win32" ? path.win32 : path.posix);

/** Chromium's `crx_file::id_util::GenerateIdForPath`, as omp's extensionIdForPath: the first 128 bits of the
 *  SHA-256 of the path's native bytes (UTF-16LE on Windows after upper-casing a drive letter), as letters a-p.
 *  omp's extension manifest has no `key`, so this path is the ONLY thing the extension id depends on. */
export function extensionIdForPath(absolutePath: string, platform: NodeJS.Platform): string {
  const bytes = platform === "win32"
    ? Buffer.from(absolutePath.replace(/^[a-z]:/, (drive) => drive.toUpperCase()), "utf16le")
    : Buffer.from(absolutePath, "utf8");
  return createHash("sha256").update(bytes).digest("hex").slice(0, 32).replace(/./g, (digit) => String.fromCharCode(97 + Number.parseInt(digit, 16)));
}

/** omp's per-user host folder (~/.omp/browser-relay): the launcher, the Windows manifest, the install registry
 *  and the `endpoints` records live here. */
export function hostDir(d: Pick<RelayHostDeps, "platform" | "home" | "env">): string {
  return pathFor(d.platform).join(d.home, d.env.PI_CONFIG_DIR || ".omp", "browser-relay");
}

/** omp's default extension folder when neither policy nor the user chose one. */
export function defaultExtensionDir(d: Pick<RelayHostDeps, "platform" | "home" | "env">): string {
  return pathFor(d.platform).join(hostDir(d), "extension");
}

/** Where each Chromium browser looks for the host's manifest on macOS and Linux (Windows uses the registry). */
export function browserManifestFiles(d: Pick<RelayHostDeps, "platform" | "home" | "env">): string[] {
  if (d.platform !== "darwin" && d.platform !== "linux") return [];
  const P = pathFor(d.platform);
  // omp 19.4.10 added Helium (`net.imput.helium`) to its Chromium profiles (ADR-0808); kept in omp's order.
  const darwin = ["Google/Chrome", "Google/Chrome Beta", "Google/Chrome Dev", "Google/Chrome Canary", "Chromium", "BraveSoftware/Brave-Browser", "net.imput.helium"];
  const linux = ["google-chrome", "google-chrome-beta", "google-chrome-unstable", "google-chrome-canary", "chromium", "BraveSoftware/Brave-Browser", "net.imput.helium"];
  const base = d.platform === "darwin" ? P.join(d.home, "Library", "Application Support") : d.env.XDG_CONFIG_HOME || P.join(d.home, ".config");
  return (d.platform === "darwin" ? darwin : linux).map((rel) => P.join(base, ...rel.split("/"), "NativeMessagingHosts", MANIFEST_FILE));
}

/** The launcher Chrome runs: omp's text for `command` + `browser-relay native-host`. */
export function launcherText(platform: NodeJS.Platform, command: readonly string[]): string {
  const argv = [...command, ...HOST_ARGS];
  if (platform !== "win32") return `#!/bin/sh\nexec ${argv.map((arg) => `'${arg.replace(/'/g, "'\\''")}'`).join(" ")}\n`;
  const line = argv.map((arg) => `"${arg.replace(/%/g, "%%")}"`).join(" ");
  return `@echo off\r\nsetlocal DisableDelayedExpansion\r\n${line}\r\nexit /b %errorlevel%\r\n`;
}

/** The manifest Chrome reads: admits connections from exactly these extension ids. */
export function manifestText(launcher: string, extensionIds: readonly string[]): string {
  const manifest = {
    name: RELAY_HOST_NAME,
    description: "omp browser native messaging host",
    path: launcher,
    type: "stdio",
    allowed_origins: [...new Set(extensionIds)].sort().map((id) => `chrome-extension://${id}/`),
  };
  return `${JSON.stringify(manifest, null, 2)}\n`;
}

/** The registry default value out of `reg query <key> /ve`; null when the key or value is absent. The value
 *  name prints localized ("(Default)", "<NO NAME>"), so it is matched by shape, not by word. */
export function parseRegDefault(output: string): string | null {
  const m = /^\s+(?:\([^)\r\n]*\)|<NO NAME>)\s+REG_SZ\s+(.+?)\s*$/m.exec(output);
  return m ? m[1]! : null;
}

/** Split a POSIX `exec 'a' 'b'` argument string the way omp's quoting writes it (single quotes, `\'` for a quote). */
function splitPosixArgv(s: string): string[] | null {
  const out: string[] = [];
  let cur = "";
  let has = false;
  for (let i = 0; i < s.length;) {
    const c = s[i]!;
    if (c === "'") {
      const end = s.indexOf("'", i + 1);
      if (end < 0) return null;
      cur += s.slice(i + 1, end); has = true; i = end + 1;
    } else if (c === "\\" && i + 1 < s.length) {
      cur += s[i + 1]; has = true; i += 2;
    } else if (c === " " || c === "\t") {
      if (has) { out.push(cur); cur = ""; has = false; }
      i++;
    } else {
      cur += c; has = true; i++;
    }
  }
  if (has) out.push(cur);
  return out;
}

/** The argv an omp launcher runs before `browser-relay native-host`; null for a file that is not an omp
 *  native-host launcher at all (so a hand-made script is never reported as LUCID's). */
export function parseLauncher(text: string, platform: NodeJS.Platform): string[] | null {
  let argv: string[] | null;
  if (platform === "win32") {
    const line = text.split(/\r?\n/).find((l) => l.startsWith('"'));
    argv = line ? [...line.matchAll(/"([^"]*)"/g)].map((m) => m[1]!.replace(/%%/g, "%")) : null;
  } else {
    const m = /^exec (.+)$/m.exec(text);
    argv = m ? splitPosixArgv(m[1]!) : null;
  }
  if (!argv || argv.length <= HOST_ARGS.length) return null;
  const tail = argv.slice(-HOST_ARGS.length);
  return tail.every((a, i) => a === HOST_ARGS[i]) ? argv.slice(0, -HOST_ARGS.length) : null;
}

/** The manifest's launcher path and admitted extension ids; null when it is not valid JSON for this host. */
export function parseManifest(text: string): { launcher: string | null; ids: string[] } | null {
  let j: unknown;
  try { j = JSON.parse(text); } catch { return null; }
  if (!j || typeof j !== "object") return null;
  const m = j as Record<string, unknown>; // a parsed JSON object; every key is checked before use below
  if (m.name !== RELAY_HOST_NAME) return null;
  const ids: string[] = [];
  if (Array.isArray(m.allowed_origins)) {
    for (const o of m.allowed_origins) {
      const id = typeof o === "string" ? /^chrome-extension:\/\/([a-p]{32})\/?$/.exec(o)?.[1] : undefined;
      if (id) ids.push(id);
    }
  }
  return { launcher: typeof m.path === "string" && m.path ? m.path : null, ids };
}

/** Is a launcher's argv exactly LUCID's gated launcher? Paths compare normalized (case-folded on Windows). Any
 *  other command, a plain omp included, starts the side panel's sessions without the security gate. */
export function launcherGated(argv: readonly string[], gated: readonly string[] | null, platform: NodeJS.Platform): boolean {
  if (!gated || argv.length !== gated.length) return false;
  const P = pathFor(platform);
  const norm = (p: string): string => { const n = P.normalize(p); return platform === "win32" ? n.toLowerCase() : n; };
  return argv.every((a, i) => norm(a) === norm(gated[i]!));
}

/** The extension id Chrome gives `dir` loaded unpacked: `_wfullpath` on Windows (links are kept), `realpath` on
 *  macOS and Linux. */
export async function unpackedExtensionId(d: Pick<RelayHostDeps, "platform" | "realpath">, dir: string): Promise<string> {
  const abs = pathFor(d.platform).resolve(dir);
  return extensionIdForPath(d.platform === "win32" ? abs : await d.realpath(abs).catch(() => abs), d.platform);
}

/** The ids omp's install registry already admits (every registered folder's path-derived id). */
async function registeredInstallIds(d: RelayHostDeps): Promise<string[]> {
  const text = await d.readText(pathFor(d.platform).join(hostDir(d), "installs.json"));
  if (!text) return [];
  let j: unknown;
  try { j = JSON.parse(text); } catch { return []; }
  const rows: unknown[] = j && typeof j === "object" && "installs" in j && Array.isArray(j.installs) ? j.installs : [];
  const ids: string[] = [];
  for (const r of rows) {
    const dir = r && typeof r === "object" && "dir" in r ? r.dir : undefined;
    if (typeof dir === "string") ids.push(extensionIdForPath(dir, d.platform));
  }
  return ids;
}

// ── Status ──────────────────────────────────────────────────────────────────────────────────────

async function liveEndpoints(d: RelayHostDeps): Promise<string[]> {
  const dir = pathFor(d.platform).join(hostDir(d), "endpoints");
  const names = await d.readDir(dir).catch(() => [] as string[]);
  const ports: number[] = [];
  for (const name of names) {
    const m = /^(\d+)-(\d+)$/.exec(name);
    if (!m) continue;
    const pid = Number(m[1]); const port = Number(m[2]);
    if (pid >= 1 && port >= 1 && port <= 65535 && d.pidAlive(pid)) ports.push(port);
  }
  return ports.map((p) => `http://127.0.0.1:${p}`);
}

/** The manifest files that exist, in lookup order. Windows: the one the registry names. */
async function registeredManifests(d: RelayHostDeps): Promise<{ registered: boolean; files: string[] }> {
  if (d.platform === "win32") {
    const r = await d.run([system32Exe("reg.exe"), "query", RELAY_REG_KEY, "/ve"], REG_TIMEOUT_MS);
    const file = r.exitCode === 0 ? parseRegDefault(r.stdout) : null;
    return { registered: !!file, files: file ? [file] : [] };
  }
  const files: string[] = [];
  for (const f of browserManifestFiles(d)) if (await d.exists(f)) files.push(f);
  return { registered: files.length > 0, files };
}

/** What an install beside the installed LUCID says instead of offering the host. */
export const BESIDE = "This preview does not install the browser relay. The installed LUCID does.";

/** Everything the Settings card and the install/auto decisions need to know about the relay host. */
export async function relayHostStatus(d: RelayHostDeps, policy: BrowserRelayPolicy): Promise<RelayHostStatus> {
  const supported = SUPPORTED.includes(d.platform);
  const extensionDir = policy.extensionDir ?? defaultExtensionDir(d);
  const extensionId = await unpackedExtensionId(d, extensionDir);
  const base = { supported, platform: d.platform, hostName: RELAY_HOST_NAME, extensionDir, extensionId, policy };
  if (d.beside) return { ...base, supported: false, registered: false, manifestPath: null, launcherPath: null, launcherTarget: null, launcherGated: null, allowedExtensionIds: [], extensionIdAllowed: false, extensionInstalled: false, endpoints: [], state: "unsupported", problems: [BESIDE], note: BESIDE };
  if (!supported) {
    return { ...base, registered: false, manifestPath: null, launcherPath: null, launcherTarget: null, launcherGated: null, allowedExtensionIds: [], extensionIdAllowed: false, extensionInstalled: false, endpoints: [], state: "unsupported", problems: [`The Chrome browser relay is not available on ${d.platform}.`] };
  }
  const { registered, files } = await registeredManifests(d);
  const problems: string[] = [];
  const allowed = new Set<string>();
  let launcher: string | null = null;
  let manifestRead = false;
  for (const f of files) {
    const text = await d.readText(f);
    const m = text === null ? null : parseManifest(text);
    if (!m) continue;
    manifestRead = true;
    m.ids.forEach((id) => allowed.add(id));
    launcher ??= m.launcher;
  }
  if (registered && !manifestRead) problems.push("The registered host manifest is missing or unreadable.");
  let launcherTarget: string[] | null = null;
  if (launcher) {
    const text = await d.readText(launcher);
    launcherTarget = text === null ? null : parseLauncher(text, d.platform);
    if (!launcherTarget) problems.push("The host launcher is missing or is not an omp launcher.");
  } else if (manifestRead) {
    problems.push("The host manifest names no launcher.");
  }
  const gated = launcherTarget ? launcherGated(launcherTarget, d.hostCommand(), d.platform) : launcher ? false : null;
  if (launcherTarget && !gated) problems.push("The host launcher does not run LUCID's gated launcher, so side-panel sessions would skip the security gate.");
  const allowedExtensionIds = [...allowed].sort();
  const extensionIdAllowed = allowed.has(extensionId);
  const extensionInstalled = await d.exists(pathFor(d.platform).join(extensionDir, "manifest.json"));
  if (registered) {
    if (!extensionIdAllowed) problems.push("The host does not admit the extension in the extension folder.");
    if (!extensionInstalled) problems.push("The extension folder has no extension in it.");
  }
  return {
    ...base, registered,
    manifestPath: files[0] ?? null, launcherPath: launcher, launcherTarget, launcherGated: gated,
    allowedExtensionIds, extensionIdAllowed, extensionInstalled,
    endpoints: await liveEndpoints(d),
    state: !registered ? "unregistered" : problems.length ? "needs-repair" : "ready",
    problems,
  };
}

// ── Install ─────────────────────────────────────────────────────────────────────────────────────

/** The argv that installs the extension and registers the host with LUCID's omp. `--dir` is always passed, so
 *  the folder (and therefore the extension id) is LUCID's decision, never omp's per-profile default. */
export function installArgv(ompBin: string, extensionDir: string, loadIntoChrome: boolean): string[] {
  return [ompBin, "browser-relay", "install", ...(loadIntoChrome ? [] : ["--no-chrome"]), "--dir", extensionDir];
}

const NO_HOST_COMMAND = "LUCID could not find its bundled bun and gated launcher, so it cannot register the browser relay host.";

/** LUCID's gated launcher as an argv: `bunBin`, the flags that keep Bun from reading the working folder's
 *  bunfig.toml and .env (ADR-0838: Chrome's host and an OS wake task start it in a project folder, whose .env could
 *  name the omp it runs), and `launcher` (harness/launcher/lucid_acp.ts). The command is saved and runs later, so its
 *  config is the empty file in LUCID's code, not the one in the start folder. Null unless both are absolute paths that exist. */
export function lucidLauncherCommand(
  o: { platform: NodeJS.Platform; bunBin: string | undefined; launcher: string; exists: (p: string) => boolean },
): string[] | null {
  const P = pathFor(o.platform);
  if (!o.bunBin || !P.isAbsolute(o.bunBin) || !o.exists(o.bunBin)) return null;
  return P.isAbsolute(o.launcher) && o.exists(o.launcher) ? [o.bunBin, ...bunIsolation(P.join(P.dirname(o.launcher), "..", "omp", "empty_bunfig.toml")), o.launcher] : null;
}

/** Where LUCID keeps its own launcher (and, on Windows, its manifest): beside omp's host files, never in place of
 *  them, because omp rewrites its own on the first launch of every new omp version (ADR-0724). */
export function lucidHostDir(d: Pick<RelayHostDeps, "platform" | "home" | "env">): string {
  return pathFor(d.platform).join(hostDir(d), "lucid");
}

const launcherName = (platform: NodeJS.Platform): string => (platform === "win32" ? "native-host.cmd" : "native-host");

/** Write LUCID's launcher (running `command`) and the manifest admitting `ids`; register it on Windows. */
async function writeHostOnly(d: RelayHostDeps, ids: readonly string[], command: readonly string[]): Promise<void> {
  const P = pathFor(d.platform);
  const launcher = P.join(lucidHostDir(d), launcherName(d.platform));
  await d.writeFile(launcher, launcherText(d.platform, command), 0o700);
  const content = manifestText(launcher, ids);
  const targets = d.platform === "win32" ? [P.join(lucidHostDir(d), MANIFEST_FILE)] : browserManifestFiles(d);
  for (const t of targets) await d.writeFile(t, content);
  // omp's version sync repoints the registered manifests at its own launcher only while that launcher exists, so
  // removing it keeps omp from ungating the host on its next upgrade. omp's own `install` puts it back; status
  // then reports the host as needing repair.
  await d.removeFile(P.join(hostDir(d), launcherName(d.platform)));
  if (d.platform === "win32") {
    const r = await d.run([system32Exe("reg.exe"), "add", RELAY_REG_KEY, "/ve", "/t", "REG_SZ", "/d", targets[0]!, "/f"], REG_TIMEOUT_MS);
    if (r.exitCode !== 0) throw new Error(`Could not register the native messaging host: ${(r.stderr || r.stdout).trim() || `reg.exe exited ${r.exitCode}`}`);
  }
}

const tail = (s: string): string => s.trim().split(/\r?\n/).slice(-6).join("\n");

let installs = 0;
/** Whether an install runs now. A restart of the engine would cut it off with omp's own launcher registered. */
export const relayInstallRunning = (): boolean => installs > 0;

/** Install or repair the relay host. Refuses (throws RelayInstallRefused) under `browserRelay: "off"`, on an
 *  unsupported platform, or for a folder that is not absolute. A failed install resolves `ok: false`. */
export async function installRelayHost(
  d: RelayHostDeps,
  policy: BrowserRelayPolicy,
  opts: { extensionDir?: string; loadIntoChrome?: boolean } = {},
): Promise<RelayInstallResult> {
  installs++;
  try { return await install(d, policy, opts); } finally { installs--; }
}

async function install(
  d: RelayHostDeps,
  policy: BrowserRelayPolicy,
  opts: { extensionDir?: string; loadIntoChrome?: boolean },
): Promise<RelayInstallResult> {
  if (policy.mode === "off") throw new RelayInstallRefused("Your organization has switched the Chrome browser relay off, so it cannot be installed.");
  if (d.beside) throw new RelayInstallRefused(BESIDE);
  if (!SUPPORTED.includes(d.platform)) throw new RelayInstallRefused(`The Chrome browser relay is not available on ${d.platform}.`);
  const P = pathFor(d.platform);
  if (opts.extensionDir !== undefined && !P.isAbsolute(opts.extensionDir)) throw new RelayInstallRefused("The extension folder must be an absolute path.");
  const ompBin = d.ompBin();
  // A bare `omp` resolves against PATH: the one omp the launcher must never be left to find on its own.
  if (!P.isAbsolute(ompBin)) throw new RelayInstallRefused("LUCID could not find its bundled omp, so the browser relay cannot be installed.");
  // Policy wins over a request: the admin's folder is the one whose id the allowlist names.
  const extensionDir = P.resolve(policy.extensionDir ?? opts.extensionDir ?? defaultExtensionDir(d));
  const extensionId = await unpackedExtensionId(d, extensionDir);
  const finish = async (how: RelayInstallResult["how"], ok: boolean, message: string, detail?: string): Promise<RelayInstallResult> => {
    const status = await relayHostStatus(d, policy);
    // A host that registered but still has something wrong (say the folder holds no extension yet) says so.
    return { ok, how, message: ok && status.problems[0] ? `${message} ${status.problems[0]}` : message, ...(detail ? { detail } : {}), extensionDir, extensionId, status };
  };
  const errText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

  let how: "omp" | "host-only";
  let detail: string | undefined;
  let failed: string | undefined;
  if (await d.canWrite(extensionDir)) {
    const r = await d.run(installArgv(ompBin, extensionDir, opts.loadIntoChrome === true), opts.loadIntoChrome ? INSTALL_CHROME_TIMEOUT_MS : INSTALL_TIMEOUT_MS);
    detail = tail(`${r.stdout}\n${r.stderr}`) || undefined;
    if (r.timedOut) failed = "omp did not finish installing the browser relay in time.";
    else if (r.exitCode !== 0) failed = `omp could not install the browser relay (exit ${r.exitCode ?? "none"}).`;
    how = "omp";
  } else {
    // Not writable (an admin-provisioned read-only folder): register the host for the folder's id and leave the files alone.
    const command = d.hostCommand();
    if (!command) return finish(null, false, NO_HOST_COMMAND);
    const ids = [...(await currentAllowedIds(d)), ...(await registeredInstallIds(d)), extensionId];
    try { await writeHostOnly(d, ids, command); } catch (e) { return finish(null, false, errText(e)); }
    how = "host-only";
  }
  // omp wrote a launcher that runs plain omp (its side-panel sessions would be ungated); point it at the gated one.
  // Also after a failed install, which may have registered its launcher before it failed.
  const after = await relayHostStatus(d, policy);
  if (after.registered && after.launcherGated === false) {
    const command = d.hostCommand();
    let why = command ? undefined : NO_HOST_COMMAND;
    if (command) try { await writeHostOnly(d, [...after.allowedExtensionIds, extensionId], command); } catch (e) { why = errText(e); }
    if (why && !failed) return finish(how, false, why, detail);
  }
  if (failed) return finish(null, false, failed, detail);
  return finish(how, true, how === "omp" ? "The Chrome browser relay is installed." : "The browser relay host is registered for the folder your administrator manages.", detail);
}

/** The ids the registered manifests admit now (kept when the host is rewritten, so another folder's id survives). */
async function currentAllowedIds(d: RelayHostDeps): Promise<string[]> {
  const { files } = await registeredManifests(d);
  const ids: string[] = [];
  for (const f of files) {
    const text = await d.readText(f);
    const m = text === null ? null : parseManifest(text);
    if (m) ids.push(...m.ids);
  }
  return ids;
}

/** At engine start. Under `browserRelay: "auto"` it registers the host; under `user` it repairs a host the user
 *  already installed whose launcher no longer runs the gated launcher (omp rewrites it on the first launch of a
 *  new omp version, and a LUCID update moves its bun). Idempotent: a ready host is left alone, so a restart
 *  rewrites nothing and runs no child process. It never loads the extension into Chrome (that can restart the
 *  user's browser); the admin's Chrome policy loads it, or the user does it once. */
export async function autoRegisterRelayHost(d: RelayHostDeps, policy: BrowserRelayPolicy): Promise<{ ran: boolean; reason: string; result?: RelayInstallResult }> {
  if (policy.mode === "off") return { ran: false, reason: "policy is off" };
  if (d.beside) return { ran: false, reason: "left to the installed LUCID" };
  if (!SUPPORTED.includes(d.platform)) return { ran: false, reason: `not available on ${d.platform}` };
  const status = await relayHostStatus(d, policy);
  if (status.state === "ready") return { ran: false, reason: "already registered" };
  if (policy.mode === "user" && status.launcherGated !== false) return { ran: false, reason: status.registered ? "nothing to repair" : "not installed" };
  const result = await installRelayHost(d, policy, { loadIntoChrome: false });
  return { ran: true, reason: result.message, result };
}

// ── The real machine ────────────────────────────────────────────────────────────────────────────

/** Runs argv, as `run_captured` of the Rust engine: a child that is late is ended with all it started, asked first
 *  where the system has a way to ask. */
async function runChild(argv: string[], timeoutMs: number): Promise<RunResult> {
  const windows = process.platform === "win32";
  try {
    // Detached: the leader of a group of its own, so that the group can be ended.
    const child = Bun.spawn(argv, { ...lucidStart(), stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true, detached: !windows });
    const endAll = (signal: "SIGTERM" | "SIGKILL"): void => {
      if (windows) { Bun.spawnSync([system32Exe("taskkill.exe"), "/PID", String(child.pid), "/T", "/F"], { windowsHide: true, stdout: "ignore", stderr: "ignore" }); return; }
      try { process.kill(-child.pid, signal); } catch { /* the group has ended */ }
    };
    let timedOut = false;
    let forGood: ReturnType<typeof setTimeout> | undefined;
    const timer = setTimeout(() => { timedOut = true; endAll("SIGTERM"); forGood = setTimeout(() => endAll("SIGKILL"), TERM_GRACE_MS); }, timeoutMs);
    try {
      const [stdout, stderr, exitCode] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
      return { exitCode: timedOut ? null : exitCode, stdout, stderr, timedOut };
    } finally {
      clearTimeout(timer);
      // What is left of the group closed its pipes but still runs.
      if (forGood) { clearTimeout(forGood); endAll("SIGKILL"); }
    }
  } catch (e) {
    return { exitCode: null, stdout: "", stderr: e instanceof Error ? e.message : String(e), timedOut: false };
  }
}

/** The text of a plain file of a normal size; null for any other and for one that cannot be read. */
async function readPlain(file: string): Promise<string | null> {
  try {
    // A pipe opens at once and is turned down, instead of waiting for a writer.
    const handle = await open(file, constants.O_RDONLY | (constants.O_NONBLOCK ?? 0));
    try {
      const info = await handle.stat();
      return info.isFile() && info.size <= READ_MAX ? await handle.readFile("utf8") : null;
    } finally { await handle.close(); }
  } catch { return null; } // absent or unreadable: status reports it as missing
}

export function realRelayHostDeps(o: { home: string; ompBin: () => string; hostCommand: () => string[] | null; beside?: boolean }): RelayHostDeps {
  return {
    beside: o.beside,
    platform: process.platform,
    home: o.home,
    env: process.env,
    ompBin: o.ompBin,
    hostCommand: o.hostCommand,
    run: runChild,
    readText: readPlain,
    exists: async (file) => { try { await stat(file); return true; } catch { return false; } },
    realpath: (p) => realpath(p),
    readDir: (dir) => readdir(dir),
    pidAlive: (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } },
    canWrite: async (dir) => {
      mustOwn("browser-relay"); // first: an install writes only after this
      const probe = path.join(dir, `.lucid-write-probe-${process.pid}`);
      try { await mkdir(dir, { recursive: true }); await writeFile(probe, ""); await rm(probe, { force: true }); return true; } catch { return false; }
    },
    writeFile: async (file, text, mode) => {
      mustOwn("browser-relay");
      await mkdir(path.dirname(file), { recursive: true });
      const staged = `${file}.${process.pid}.tmp`;
      try { await writeFile(staged, text, mode === undefined ? undefined : { mode }); await rename(staged, file); }
      catch (e) { await rm(staged, { force: true }).catch(() => {}); throw e; }
    },
    removeFile: async (file) => { mustOwn("browser-relay"); await rm(file, { force: true }); },
  };
}
