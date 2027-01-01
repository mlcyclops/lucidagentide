// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the real_*.ts programs of a group in Rust share: a LUCID of temporary folders (home, data root, workspace) with
// the house fake agent, and front doors on it before the REAL engine (desktop/dev.ts).

import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createServer, type AddressInfo } from "node:net";
import { tmpdir, userInfo } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";
import { handoffLine } from "../../../../desktop/engine_handoff.ts";
import { buildFakeOmp, isolatedHome } from "../../../../desktop/scripts/demo_fake_omp.ts";

export const REPO = join(import.meta.dir, "..", "..", "..", "..");
export const WINDOWS = process.platform === "win32";
/** The UI token of the start line. */
export const UI = "ui".padEnd(64, "0");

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

/** Has the front door of `root` find the agent of `omp` as the package it starts: the Rust engine runs no other script. */
function asPackage(root: string): void {
  const [shim, dist] = [join(root, "shim", "bin", "omp"), join(root, "omp", "dist")];
  mkdirSync(dist, { recursive: true });
  writeFileSync(join(root, "omp", "package.json"), JSON.stringify({ name: "@oh-my-pi/pi-coding-agent", version: "19.6.0", type: "module" }));
  renameSync(shim, join(dist, "cli.js"));
  symlinkSync(join(dist, "cli.js"), shim);
}

/** PATH without bubblewrap, for an agent that needs this checkout and bun: on Linux one folder of links to all of
 *  `path` but that. */
export function withoutSandbox(path: string, links: string): string {
  if (process.platform !== "linux") return path;
  mkdirSync(links);
  for (const dir of path.split(delimiter)) {
    let names: string[] = [];
    try { names = readdirSync(dir); } catch { /* named on PATH and not there */ }
    for (const name of names) if (name !== "bwrap") try { symlinkSync(join(dir, name), join(links, name)); } catch { /* an earlier folder has it */ }
  }
  return links;
}

/** A keyring of the system in `root`, kept in files. */
export function asKeyring(root: string): void {
  const ring = join(root, "keyring");
  writeFileSync(join(root, "bin", "secret-tool"), `#!/bin/sh
for last; do :; done
case "$1" in
  store) cat > "${ring}-$last" ;;
  lookup) cat "${ring}-$last" 2>/dev/null ;;
  search) [ ! -f "${ring}-$last" ] || cat "${ring}-$last" ;;
  *) exit 1 ;;
esac
`, { mode: 0o755 });
}

/** omp's store of sign-ins, as omp makes it, with the rows `sql` puts in. */
export function withStore(home: string, sql = ""): void {
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  const db = new Database(join(home, ".omp", "agent", "agent.db"));
  db.exec("create table auth_credentials (id integer primary key autoincrement, provider text not null, credential_type text not null, data text not null default '{}', disabled_cause text, identity_key text, created_at integer not null default 0, updated_at integer not null default 0)");
  if (sql) db.exec(sql);
  db.close();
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
  if (!process.argv[2]) throw new Error(`usage: bun ${basename(Bun.main)} <lucid-engine-rs>`);
  const binary = resolve(process.argv[2]);
  // By its long name: a container of Windows is given folders by name.
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-real-")));
  // What another program gave LUCID's container in the temporary folder for good does not count in here.
  if (WINDOWS) await Bun.$`icacls ${root} /inheritance:r /grant:r ${`${userInfo().username}:(OI)(CI)F`} ${"*S-1-5-18:(OI)(CI)F"} ${"*S-1-5-32-544:(OI)(CI)F"}`.quiet();
  const [data, home, ws, bin] = ["data", "home", join("home", "ws"), "bin"].map((d) => { const p = join(root, d); mkdirSync(p, { recursive: true }); return p; }) as [string, string, string, string];
  // The desktop app names no settings file: with the real omp its own places count, also for what omp is given.
  const settings = join(data, prelude === "real omp" ? "lucid-gui.json" : "gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: ws }));
  let omp = join(REPO, "node_modules", ".bin", WINDOWS ? "omp.exe" : "omp");
  if (prelude !== "real omp") {
    omp = buildFakeOmp(join(root, "shim"), REPO, prelude(root));
    asPackage(root);
  }
  // The gate of the real omp keeps its database in the checkout; real_usage.ts runs only without one.
  const database = (): string[] => [...new Bun.Glob("agent_obs.duckdb*").scanSync(REPO)];
  const users = database().length > 0;
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|PORT$)/i.test(k)) env[k] = v;
  if (WINDOWS) mkdirSync(env.LOCALAPPDATA = join(home, "AppData", "Local"), { recursive: true });
  Object.assign(env, isolatedHome(home), {
    LUCID_DATA_ROOT: data, ...(prelude === "real omp" ? {} : { LUCID_GUI_SETTINGS_FILE: settings }), LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0",
    LUCID_ENGINE_HANDOFF: "stdin", PATH: [bin, dirname(process.execPath), prelude === "real omp" ? env.PATH : withoutSandbox(env.PATH ?? "", join(root, "links"))].join(delimiter),
  });
  const doors: Door[] = [];
  const logs: string[] = [];
  /** One LUCID of this home folder and this workspace, with the data folder `data` of its own. */
  const at = async (data: string, env: Record<string, string>) => {
    const port = await freePort();
    const owners = join(data, "owners.json");
    const log = join(data, "log");
    logs.push(log);
    const ask = (method: string, path: string, body?: unknown): Promise<Response> =>
      fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "x-lucid-token": UI, "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(60_000) });

    return {
      root, data, home, ws, ask, port, env,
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
      /** Waits until `owner` answers for the chat. During a change of owner the front door refuses, also without a date. */
      async chatWith(owner: "rust" | "typescript"): Promise<void> {
        await until(`the ${owner} engine to have the chat`, async () => {
          const status = await ask("GET", "/api/chat/status");
          return status.ok && status.headers.has("date") === (owner === "typescript");
        });
      },
      /** Asks the engine itself, past the front door. */
      direct(path: string): Promise<Response> {
        const { socket }: { socket: string } = JSON.parse(readFileSync(join(data, `lucid-front-door-${port}.json`), "utf8"));
        return fetch(`http://127.0.0.1${path}`, { unix: socket, headers: { host: `127.0.0.1:${port}`, "x-lucid-token": UI } });
      },
      /** Ends a front door as if it crashed, with its engine and the agents of both. */
      async crash(door: Door): Promise<void> {
        const { pid } = JSON.parse(readFileSync(join(data, `lucid-front-door-${port}.json`), "utf8"));
        for (const one of [door.pid, pid]) try { process.kill(one, "SIGKILL"); } catch { /* ended with the other */ }
        await door.exited;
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
          for (const file of [...logs, join(home, ".omp", "lucid-acp.log")]) { // the engines, and what omp said
            if (existsSync(file)) console.error(readFileSync(file, "utf8").slice(-4000));
          }
          console.error(e); // before the cleanup, which can fail too
          throw e;
        } finally {
          for (const door of doors) {
            // Windows keeps the files of a program that still runs, and the engine outlives a front door that is killed.
            if (WINDOWS) await Bun.$`powershell -NoProfile -Command ${`Get-CimInstance Win32_Process -Filter "ProcessId=${door.pid} OR ParentProcessId=${door.pid}" | ForEach-Object { taskkill /PID $_.ProcessId /T /F }`}`.nothrow().quiet();
            door.kill("SIGKILL");
            await door.exited;
          }
          rmSync(root, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
          if (!users) for (const file of database()) rmSync(join(REPO, file), { force: true, maxRetries: 20, retryDelay: 100 });
        }
      },
    };
  };
  return {
    ...await at(data, env),
    /** Another LUCID beside it, as the released app and a second one of the same user are. */
    async beside() {
      const other = mkdtempSync(join(root, "data-"));
      const own = join(other, prelude === "real omp" ? "lucid-gui.json" : "gui.json");
      writeFileSync(own, JSON.stringify({ workspace: ws }));
      return at(other, { ...env, LUCID_DATA_ROOT: other, ...(env.LUCID_GUI_SETTINGS_FILE ? { LUCID_GUI_SETTINGS_FILE: own } : {}) });
    },
  };
}
