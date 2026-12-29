// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/engine_endpoint.ts - P-ENDPOINT.1 (ADR-0789): where a held lane finds the engine that holds it NOW.
//
// A lane under lucid-holder outlives the engine that started it (ADR-0534), and every URL that engine handed it
// names that engine's port. ADR-0544 made the next engine accept the lane's calls (the per-lane channel key), but a
// next engine on ANOTHER port never saw them: the main process rolls the bind off a busy default port (ADR-0458),
// and a restart with PORT set elsewhere does the same. The lane then called a dead port for the rest of its life: the
// commit gate failed open, operator notes and check-ins never arrived.
//
// So the engine that owns the holder records writes its port to `engine-endpoint.json` beside them (the 0700
// lane-holders folder of its data root) once it is bound, atomically, and each held lane is told the file's path at
// launch (LUCID_ENGINE_ENDPOINT). engineFetch reads the file on every call and sends to the port it names. Only the
// port moves: the host stays loopback, and the answer must still carry the channel proof of an engine that holds the
// lane, so a file naming the wrong port gets a refused or unproven answer, never a trusted one. The file carries no
// credential.

import { readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";

/** The variable a held lane finds the endpoint file in. */
export const ENDPOINT_ENV = "LUCID_ENGINE_ENDPOINT";
/** The file's name inside the lane-holders folder. */
export const ENDPOINT_FILE = "engine-endpoint.json";

/** What the file holds: the engine's loopback port and its pid (for a person reading it). */
export interface EngineEndpoint { v: 1; port: number; pid: number }

/** The endpoint file of a lane-holders folder. */
export function endpointPath(dir: string): string { return join(dir, ENDPOINT_FILE); }

const validPort = (p: unknown): p is number => typeof p === "number" && Number.isInteger(p) && p > 0 && p < 65536;

/** Write the file 0600 via a temp file and a rename, so a lane reading it sees the old port or the new one, never a
 *  torn file. The temp name carries the pid, so a crashed write leaves only a temp file nobody reads. A write that
 *  fails removes the old file (and the temp file) before it throws: a file left naming the previous engine's port
 *  would send held lanes there, while no file sends them to the port they were launched with (review of #868). */
export function writeEngineEndpoint(path: string, port: number, pid: number = process.pid): void {
  const tmp = `${path}.${pid}.tmp`;
  try {
    if (!validPort(port)) throw new RangeError(`not a port: ${port}`);
    writeFileSync(tmp, JSON.stringify({ v: 1, port, pid } satisfies EngineEndpoint), { mode: 0o600 });
    renameSync(tmp, path);
  } catch (err) {
    for (const p of [tmp, path]) { try { rmSync(p, { force: true }); } catch { /* best effort: nothing more to do */ } }
    throw err;
  }
}

/** The file's record (its pid unchecked), or null when there is no file or it is unreadable or off-shape. */
function readEndpoint(path: string): { port: number; pid?: unknown } | null {
  let d: unknown;
  try { d = JSON.parse(readFileSync(path, "utf8")); } catch { return null; }
  const r = d as { v?: unknown; port?: unknown } | null;
  return r?.v === 1 && validPort(r.port) ? (r as { port: number }) : null;
}

/** The port the file names, or null when there is no file or it is unreadable or off-shape. */
export function readEnginePort(path: string | undefined): number | null {
  return (path && readEndpoint(path)?.port) || null;
}

/** Whether the file names another engine that runs: its pid lives and is not this process's, and its port accepts a
 *  connection within 5 s (a refused one says so at once). Both, since the pid can be another program's by now, and nobody answers the lanes on a
 *  dead port. A busy engine still accepts. `alive` is pidAlive of desktop/engine_discovery.ts, handed in because the
 *  lanes' omp extensions load this module. */
export async function namesAnotherEngine(path: string, alive: (pid: number) => boolean): Promise<boolean> {
  const e = readEndpoint(path);
  const pid = e?.pid;
  if (!e || typeof pid !== "number" || !Number.isInteger(pid) || pid <= 0 || pid === process.pid || !alive(pid)) return false;
  const { promise, resolve } = Promise.withResolvers<boolean>();
  const socket = connect({ host: "127.0.0.1", port: e.port });
  const end = (accepted: boolean): void => { socket.destroy(); resolve(accepted); };
  socket.setTimeout(5000, () => end(false));
  socket.once("connect", () => end(true));
  socket.once("error", () => end(false));
  return promise;
}

/** Point a loopback `url` at the port the endpoint file names. A URL that is not loopback, or no readable file, is
 *  left as it is (the port the lane was launched with). */
export function retargetToEngine(url: URL, path: string | undefined): void {
  if (url.hostname !== "127.0.0.1" && url.hostname !== "localhost") return;
  const port = readEnginePort(path);
  if (port !== null) url.port = String(port);
}
