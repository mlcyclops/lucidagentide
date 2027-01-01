// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the real_*.ts programs of a group in Rust share: a LUCID of temporary folders (home, data root, workspace) with
// the house fake agent, and front doors on it before the REAL engine (desktop/dev.ts).

import { mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer, type AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, join } from "node:path";
import { handoffLine } from "../../../../desktop/engine_handoff.ts";
import { buildFakeOmp, isolatedHome } from "../../../../desktop/scripts/demo_fake_omp.ts";

export const REPO = join(import.meta.dir, "..", "..", "..", "..");
export const WINDOWS = process.platform === "win32";
/** The UI token of the start line. */
const UI = "ui".padEnd(64, "0");

export const check = (what: string, ok: unknown, detail: unknown = ""): void => {
  if (!ok) throw new Error(`FAIL: ${what} ${JSON.stringify(detail)}`);
  console.log(`  ok  ${what}`);
};
export const until = async <T>(what: string, probe: () => Promise<T>): Promise<NonNullable<T>> => {
  for (const end = Date.now() + 60_000; Date.now() < end; await Bun.sleep(100)) {
    const v = await probe().catch(() => null);
    if (v) return v;
  }
  throw new Error(`timed out waiting for ${what}`);
};

/** Has the front door of `root` find the agent of `omp` as the package it starts: the Rust engine runs no other script.
 *  Gives the file the agent writes its trace to. */
export function asPackage(root: string): string {
  const [shim, dist] = [join(root, "shim", "bin", "omp"), join(root, "omp", "dist")];
  mkdirSync(dist, { recursive: true });
  writeFileSync(join(root, "omp", "package.json"), JSON.stringify({ name: "@oh-my-pi/pi-coding-agent", version: "19.6.0", type: "module" }));
  renameSync(shim, join(dist, "cli.js"));
  symlinkSync(join(dist, "cli.js"), shim);
  return join(root, "trace");
}

export type Door = Bun.Subprocess<"pipe", "ignore", Bun.BunFile>;
/** An answer of a route, and which program gave it. */
export interface Reply<T> { by: "rust" | "typescript"; data: T }

export async function freePort(): Promise<number> {
  const probe = createServer();
  const listening = Promise.withResolvers<void>();
  probe.listen(0, "127.0.0.1", listening.resolve);
  await listening.promise;
  const { port } = probe.address() as AddressInfo; // a TCP server that listens has this shape
  probe.close();
  return port;
}

/** The LUCID of one run. The program's one argument is lucid-engine-rs; `prelude` makes, from the temporary root, the
 *  code that every start of the agent runs first. "real omp": the one of this checkout, in the sandbox of this machine. */
export async function lucid(prelude: ((root: string) => string) | "real omp") {
  const binary = process.argv[2];
  if (!binary) throw new Error(`usage: bun ${basename(Bun.main)} <lucid-engine-rs>`);
  // By its long name: a container of Windows is given folders by name.
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-real-")));
  const [data, home, ws, bin] = ["data", "home", join("home", "ws"), "bin"].map((d) => { const p = join(root, d); mkdirSync(p, { recursive: true }); return p; }) as [string, string, string, string];
  const settings = join(data, "gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: ws }));
  let omp = join(REPO, "node_modules", ".bin", WINDOWS ? "omp.exe" : "omp");
  if (prelude !== "real omp") {
    omp = buildFakeOmp(join(root, "shim"), REPO, prelude(root));
    writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 }); // the fake agent needs this checkout and bun
  }
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  if (WINDOWS) mkdirSync(env.LOCALAPPDATA = join(home, "AppData", "Local"), { recursive: true });
  Object.assign(env, isolatedHome(home), {
    LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
    LUCID_ENGINE_HANDOFF: "stdin", PATH: [bin, dirname(process.execPath), env.PATH].join(delimiter),
  });
  const port = await freePort();

  const owners = join(root, "owners.json");
  const log = join(root, "log");
  const doors: Door[] = [];
  const ask = (method: string, path: string, body?: unknown): Promise<Response> =>
    fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "x-lucid-token": UI, "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(60_000) });

  return {
    root, data, home, ws, ask,
    /** A request of a group. The front door sets no date on an answer of its own, the engine does. */
    async reply<T>(path: string, method = "GET", body?: unknown): Promise<Reply<T>> {
      const r = await ask(method, path, body);
      const parsed = await r.json() as { ok: boolean; data: T }; // the engine's own answer; each check reads it
      if (r.status !== 200 || !parsed.ok) throw new Error(`FAIL: ${method} ${path} ${r.status} ${JSON.stringify(parsed)}`);
      return { by: r.headers.has("date") ? "typescript" : "rust", data: parsed.data };
    },
    /** What the front door and the engine wrote so far. */
    log: (): string => readFileSync(log, "utf8"),
    /** Starts a front door and waits for its engine. Without `to` the built-in table of owners counts. */
    async start(to: Record<string, "rust" | "typescript"> = {}, line: { ompIdleMs?: number } = {}): Promise<Door> {
      writeFileSync(owners, JSON.stringify(to));
      const door: Door = Bun.spawn([binary, "--port", String(port), "--owners", owners, "--engine-folder", REPO, "--", process.execPath, join(REPO, "desktop", "dev.ts")], { cwd: root, env, stdin: "pipe", stdout: "ignore", stderr: Bun.file(log) });
      doors.push(door);
      door.stdin.write(handoffLine({ mainToken: UI, ...line }));
      await door.stdin.flush();
      await until("the engine", async () => (await ask("GET", "/api/health")).ok);
      return door;
    },
    /** Has a running front door read `to` as its owners. */
    async give(door: Door, to: Record<string, "rust" | "typescript">): Promise<void> {
      writeFileSync(owners, JSON.stringify(to));
      door.stdin.write("owners\n");
      await door.stdin.flush();
    },
    /** Asks the engine itself, past the front door. */
    direct(path: string): Promise<Response> {
      const { socket }: { socket: string } = JSON.parse(readFileSync(join(data, `lucid-front-door-${port}.json`), "utf8"));
      return fetch(`http://127.0.0.1${path}`, { unix: socket, headers: { host: `127.0.0.1:${port}`, "x-lucid-token": UI } });
    },
    /** Ends a front door as the app does. Windows has no signal that a program could answer. */
    async stop(door: Door): Promise<void> {
      door.kill("SIGTERM");
      if (WINDOWS) await door.exited;
      else check("it ends well", (await door.exited) === 0);
    },
    /** Runs `scenario`, shows the end of the front door's log when it fails, and removes everything at the end. */
    async run(scenario: () => Promise<void>): Promise<void> {
      try {
        await scenario();
        console.log("\nall passed");
      } catch (e) {
        console.error(readFileSync(log, "utf8").slice(-4000));
        throw e;
      } finally {
        for (const door of doors) {
          door.kill("SIGKILL");
          await door.exited;
        }
        rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
      }
    },
  };
}
