// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Herd (ADR-0541): a cockpit INSTANCE and the files it owns. Every one of them lives under the add-on's
// data dir (LUCID_PLUGIN_DATA when the IDE's plugin runtime or `lucid herd` starts Herd), never beside
// the classic cockpit's files:
//
//   cockpit-<name>-spaces.json            the layout (+ .bak, the write before it)       ADR-0490 items 4, 5
//   cockpit-snapshots/<name>/             the last SNAPSHOTS_KEPT layout writes           ADR-0490 item 5
//   cockpit-<name>-agent-priorities.json  the AGENTS panel's display order                ADR-0490 item 4
//   run/<name>/cockpit-discovery-<pid>.json  the control server's discovery file (0600)   ADR-0490 item 6
//   cockpit-<name>-server.log             a detached server's output (0600)
//
// One discovery folder per instance means the core control client (cockpit_control.ts connectCockpit) finds
// exactly that instance's server, through the same nonce handshake, with no name in the file format.
// The classic `cockpit-spaces.json` is only READ, once, to seed instance `main` when it has nothing yet.
//
// Pure apart from the file reads and writes it names; no Bun-only API, so the Node-side runtime host
// (runtime_host.ts) can use it too.

import { existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { pluginDataDir } from "../../../desktop/plugins/installed.ts";
import { callCockpit, connectCockpit, verifyCockpit, type CockpitDiscovery, type CockpitReply } from "../../../harness/launcher/cockpit_control.ts";
import { adoptLegacy, CockpitOpError, loadSpaces, Spaces, spacesPath } from "../../../harness/launcher/cockpit_spaces.ts";

export const HERD_ID = "herd";
export const DEFAULT_INSTANCE = "main";
/** An instance name lands in file and folder names, so it is lowercase letters, digits, `-` and `_`,
 *  1-32, starting alphanumeric: no path separator, no dot, and no two names that a case-blind file
 *  system (Windows, macOS) folds together. */
export const INSTANCE_NAME_RE = /^[a-z0-9][a-z0-9_-]{0,31}$/;

type Env = Readonly<Record<string, string | undefined>>;

/** The instance name, or CockpitOpError("bad_name"). Undefined is the default instance. */
export function instanceName(raw: string | undefined): string {
  if (raw === undefined) return DEFAULT_INSTANCE;
  if (!INSTANCE_NAME_RE.test(raw)) throw new CockpitOpError("bad_name", `an instance name is 1-32 of a-z 0-9 - _, starting with a letter or digit (got "${raw}")`);
  return raw;
}

/** The add-on's data dir: the runtime's (or `lucid herd`'s) LUCID_PLUGIN_DATA, else the same folder
 *  the IDE gives the installed plugin. */
export function herdDataDir(env: Env): string {
  return env.LUCID_PLUGIN_DATA || pluginDataDir(HERD_ID);
}

export interface InstancePaths { name: string; spaces: string; priorities: string; snapshots: string; run: string; log: string }

export function instancePaths(data: string, name: string): InstancePaths {
  return {
    name,
    spaces: adoptLegacy(join(data, `cockpit-${name}-spaces.json`), [".bak"]),
    priorities: adoptLegacy(join(data, `cockpit-${name}-agent-priorities.json`)),
    snapshots: join(adoptLegacy(join(data, "cockpit-snapshots")), name),
    run: join(data, "run", name),
    log: join(data, `cockpit-${name}-server.log`),
  };
}

/** The newest server of instance `name` that wins the nonce handshake, or null. */
export async function connectInstance(data: string, name: string, fetchImpl: typeof fetch = fetch): Promise<CockpitDiscovery | null> {
  return connectCockpit(instancePaths(data, name).run, fetchImpl);
}

/** `lucid herd server list`: every instance with a verified server, by name. */
export async function liveInstances(data: string, fetchImpl: typeof fetch = fetch): Promise<{ name: string; pid: number; port: number }[]> {
  let names: string[];
  try { names = readdirSync(join(data, "run")); } catch { return []; }
  const out: { name: string; pid: number; port: number }[] = [];
  for (const name of names.filter((n) => INSTANCE_NAME_RE.test(n)).sort()) {
    const d = await connectInstance(data, name, fetchImpl);
    if (d) out.push({ name, pid: d.pid, port: d.port });
  }
  return out;
}

/** True while process `pid` exists (EPERM: it exists, owned by someone else). */
export function pidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return errCode(e) === "EPERM"; }
}

function errCode(e: unknown): unknown {
  return e instanceof Error && "code" in e ? e.code : undefined;
}

const lockPid = (path: string): number | null => {
  let raw: string;
  try { raw = readFileSync(path, "utf8"); } catch { return null; }
  const pid = Number(raw.trim());
  return Number.isInteger(pid) && pid > 0 ? pid : 0; // 0: unreadable content, a torn or foreign file
};

/** ADR-0563: one server per instance name. `run/<name>/server.lock` is created O_EXCL with this
 *  pid before the "already running" check and held for the server's life. A lock whose pid is not
 *  alive is stale and reclaimed (moved aside first, so two reclaimers cannot both win). Returns the
 *  release, or the live holder's pid. */
export function acquireInstanceLock(data: string, name: string, pid = process.pid, alive: (pid: number) => boolean = pidAlive): { release(): void } | { heldBy: number } {
  const dir = instancePaths(data, name).run;
  const path = join(dir, "server.lock");
  mkdirSync(dir, { recursive: true });
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      writeFileSync(path, `${pid}\n`, { flag: "wx", mode: 0o600 });
      let released = false;
      return {
        release() {
          if (released) return;
          released = true;
          if (lockPid(path) === pid) rmSync(path, { force: true });
        },
      };
    } catch (e) {
      if (errCode(e) !== "EEXIST") throw e;
    }
    const holder = lockPid(path);
    if (holder === null) continue; // gone between the create and the read: try again
    if (holder > 0 && alive(holder)) return { heldBy: holder };
    const aside = `${path}.stale-${pid}`;
    try { renameSync(path, aside); } catch { continue; } // another reclaimer moved it first
    const moved = lockPid(aside);
    if (moved !== null && moved > 0 && moved !== holder && alive(moved)) {
      // A live server's fresh lock was moved, not the stale one: put it back and yield to it.
      try { writeFileSync(path, `${moved}\n`, { flag: "wx", mode: 0o600 }); } catch { /* a third one holds it */ }
      rmSync(aside, { force: true });
      return { heldBy: moved };
    }
    rmSync(aside, { force: true });
  }
  const holder = lockPid(path);
  return { heldBy: holder ?? 0 };
}

/** How long a stop waits for a server to be gone: a spawned engine is stopped and awaited first. */
export const STOP_WAIT_MS = 60_000;

export type StopResult = { ok: true } | { ok: false; error: string; message: string };

/** `lucid herd server stop`: ask the verified server `cockpit` to stop, then wait until it no longer
 *  answers its handshake (at most `waitMs`), so the next command never races the shutdown. */
export async function stopInstance(cockpit: CockpitDiscovery, name: string, waitMs = STOP_WAIT_MS): Promise<StopResult> {
  let r: CockpitReply;
  try { r = await callCockpit(cockpit, ["server", "stop"]); }
  catch (e) { return { ok: false, error: "cockpit_unreachable", message: e instanceof Error ? e.message : String(e) }; }
  if (r.status !== 200 || r.body.ok !== true) {
    return { ok: false, error: typeof r.body.error === "string" ? r.body.error : "refused", message: typeof r.body.message === "string" ? r.body.message : `server stop -> ${r.status}` };
  }
  const deadline = Date.now() + waitMs;
  while (Date.now() < deadline && (await verifyCockpit(cockpit))) await sleep(200);
  if (await verifyCockpit(cockpit)) return { ok: false, error: "stop_timeout", message: `Herd instance "${name}" (pid ${cockpit.pid}) still answers after ${waitMs / 1000}s` };
  return { ok: true };
}

/** ADR-0563: every verified instance in `data` stopped through the same path as `server stop`,
 *  in parallel, each awaited with `waitMs`. `failed` names each one that would not stop. */
export async function stopAllInstances(data: string, waitMs = STOP_WAIT_MS): Promise<{ stopped: string[]; failed: { name: string; error: string; message: string }[] }> {
  const results = await Promise.all((await liveInstances(data)).map(async ({ name }) => {
    const cockpit = await connectInstance(data, name);
    return { name, r: cockpit ? await stopInstance(cockpit, name, waitMs) : ({ ok: true } as const) };
  }));
  return {
    stopped: results.filter((x) => x.r.ok).map((x) => x.name),
    failed: results.flatMap(({ name, r }) => (r.ok ? [] : [{ name, error: r.error, message: r.message }])),
  };
}

export const SNAPSHOTS_KEPT = 10;
const SNAPSHOT_RE = /^\d{13}-\d{6}\.json$/;

/** tmp + rename, 0600: a crash mid-write leaves the previous file, never a torn one. */
export function writeAtomic(path: string, body: string): void {
  mkdirSync(dirname(path), { recursive: true });
  const tmp = `${path}.tmp-${process.pid}`;
  writeFileSync(tmp, body, { mode: 0o600 });
  renameSync(tmp, path);
}

/** The layout file of one instance with its durability (ADR-0490 item 5): every write that changes
 *  the layout also lands as a snapshot (the newest SNAPSHOTS_KEPT are kept) and the write before it
 *  as `<file>.bak`. A layout file that is there but off-shape (truncated, NUL-filled, hand-edited
 *  wrong) restores from the newest snapshot that parses, then the .bak; a MISSING file is a fresh
 *  instance, not a failure. */
export class LayoutStore {
  #last = "";
  #seq = 0;
  constructor(readonly path: string, readonly snapshots: string) {}

  /** Snapshot names, oldest first (the names sort by write time). */
  #names(): string[] {
    try { return readdirSync(this.snapshots).filter((n) => SNAPSHOT_RE.test(n)).sort(); } catch { return []; }
  }

  /** Never written: no layout file and no snapshot. */
  fresh(): boolean {
    return !existsSync(this.path) && this.#names().length === 0;
  }

  /** `restored` names where the layout came from when the file itself did not parse (null = it did,
   *  or there was nothing to restore). */
  load(isDeck: (deck: string) => boolean): { spaces: Spaces | null; restored: string | null } {
    let raw: string;
    try { raw = readFileSync(this.path, "utf8"); } catch { return { spaces: null, restored: null }; }
    const direct = Spaces.restore(raw, isDeck);
    if (direct) { this.#last = raw; return { spaces: direct, restored: null }; }
    const candidates = [...this.#names().reverse().map((n) => join(this.snapshots, n)), `${this.path}.bak`];
    for (const file of candidates) {
      let body: string;
      try { body = readFileSync(file, "utf8"); } catch { continue; }
      const spaces = Spaces.restore(body, isDeck);
      if (spaces) return { spaces, restored: file };
    }
    return { spaces: null, restored: null };
  }

  /** Write the layout when it changed; never throws (the layout is convenience, never fatal). */
  save(spaces: Spaces): void {
    const body = JSON.stringify(spaces) + "\n";
    if (body === this.#last) return;
    try {
      if (this.#last) writeFileSync(`${this.path}.bak`, this.#last, { mode: 0o600 });
      writeAtomic(this.path, body);
      this.#last = body;
      mkdirSync(this.snapshots, { recursive: true });
      writeFileSync(join(this.snapshots, `${Date.now()}-${String(this.#seq++ % 1_000_000).padStart(6, "0")}.json`), body, { mode: 0o600 });
      const names = this.#names();
      for (const old of names.slice(0, Math.max(0, names.length - SNAPSHOTS_KEPT))) rmSync(join(this.snapshots, old), { force: true });
    } catch { /* a full disk or a read-only data dir costs the layout, never the server */ }
  }
}

/** Instance `main` on its very first start (no layout, no snapshot) begins from the classic cockpit's
 *  layout in `classicDir`, READ only: the classic file is never written (spacesPath may move a pre-ADR-0750 `hub-spaces.json` to its new name first, as core itself would). Null when the
 *  instance has history, is not `main`, or the classic layout is missing or off-shape. */
export function classicSeed(store: LayoutStore, name: string, classicDir: string | null, isDeck: (deck: string) => boolean): Spaces | null {
  if (name !== DEFAULT_INSTANCE || classicDir === null || !store.fresh()) return null;
  return loadSpaces(spacesPath(classicDir), isDeck);
}
