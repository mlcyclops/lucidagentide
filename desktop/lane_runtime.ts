// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/lane_runtime.ts - P-HOLDER.2 (ADR-0574): held lanes run from a copy of the runtime, one per app version,
// outside the install folder.
//
// A held lane (lane_holder.ts) outlives the IDE on purpose. Its processes (lucid-holder, omp, bun, the Python the
// scanner runs) used to run from the install folder, so while any held lane was alive an update could not replace
// those files: the install-on-close watcher waited forever and an NSIS install would fail on the locked files. Now
// the engine copies what a held lane executes into `<data root>/lane-runtime/<key>/` (same layout as `resources/`:
// `repo/` without the big binaries in `repo/bin` except the holder and the AppContainer helper, `runtimes/bun`,
// `runtimes/python-<os>-<arch>`, and on Windows `mxc/<os>-<arch>/wxc-exec.exe` for contained lanes, P-SANDBOX.21),
// and a held lane's command, arguments and environment are pointed at that copy. An update then replaces the install
// folder while those lanes keep running on the copy they started from; a lane picks up the new version when it is
// started again.
//
// The key names the build (the repo's version and the size and time of the files a lane runs), so two builds with the
// same version number (a local build and the CI one) get their own copies. The copy is made once per key, in the
// background when the engine starts, written under a partial name and renamed when complete. A copy is deleted only
// when it is not the current one and no held lane's record names it (deleting files under a running lane would break
// it). Only a packaged install has one: in a source checkout lanes run from the checkout, as before.
//
// Rewriting is by prefix and only to paths that exist in the copy: anything the copy does not carry (the IDE's own
// big binaries in repo/bin, which an agent runs only briefly) keeps its install path.
//
// P-HOLDER.3 (ADR-0606): omp's Python kernel (the eval tool) picks its interpreter itself, and without a venv of the
// lane's own it took omp's managed ~/.omp/python-env, a venv that may be built on the install folder's Python, so a
// held lane's kernel still pinned the install folder (issue #633). Each copy therefore carries `lane-python.yml`, an
// omp settings overlay naming the copy's interpreter (`python.interpreter`), and a held lane's PI_CONFIG_FILES lists
// it. The bundled Python needs no packages for omp's runner, so no venv is built.
//
// LUCID_LANE_RUNTIME=lean (only the Rust app sets it): nothing is copied until the first held lane needs it (or the
// "New agent" form opens), and the install's own holder makes the copy (native/lucid-holder stage.rs): only what a
// lane runs, each file a clone where the file system can, else a copy, once however many ask, and whole or not at all.

import { createHash } from "node:crypto";
import { existsSync, lstatSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { copyFile, mkdir, readdir, rename, rm, stat, writeFile } from "node:fs/promises";
import { basename, delimiter, dirname, join, sep } from "node:path";
import { resolvedRepo } from "./repo_root.ts";
import { system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833): System32 tools by absolute path

const COMPLETE = ".complete";
/** The lock the holder's `stage` takes in the copies' folder (stage.rs LOCK). */
const STAGE_LOCK = ".stage.lock";
/** P-HOLDER.3 (ADR-0606): the omp settings overlay in a copy that names the copy's Python as omp's interpreter. */
export const PYTHON_OVERLAY = "lane-python.yml";

/** The overlay body: omp's `python.interpreter` set to `python`. The path is a JSON string, which YAML reads as a
 *  double-quoted scalar with the same escapes, so a Windows path's backslashes survive. */
export function pythonOverlayYaml(python: string): string {
  return `# Written by LUCID with this lane runtime copy (P-HOLDER.3). Held lanes' Python kernels run on the copy.\npython:\n  interpreter: ${JSON.stringify(python)}\n`;
}
/** How often, and how patiently, the finished copy's rename is retried while Windows holds its files (3.6 s in all). */
const RENAME_RETRIES = 8;
const RENAME_BACKOFF_MS = 100;
/** How many files are copied at once. */
const COPY_PARALLEL = 16;
/** How long the holder's `stage` may take before it is stopped and the copy counts as failed. */
const STAGE_LIMIT_MS = 5 * 60_000;

/** True when `path` is a folder itself, not a link to one. */
function isFolder(path: string): boolean {
  try { return lstatSync(path).isDirectory(); } catch { return false; }
}
/** A finished copy: a folder of its own that holds the marker. */
function whole(dir: string): boolean {
  return isFolder(dir) && existsSync(join(dir, COMPLETE));
}
function sha256File(path: string): string | null {
  try { return createHash("sha256").update(readFileSync(path)).digest("hex"); } catch { return null; }
}

export interface LaneRuntimeOptions {
  /** The install's `resources` folder (holds `repo/` and `runtimes/`). */
  resources: string;
  /** Where the copies live: `<data root>/lane-runtime`. */
  root: string;
  platform?: NodeJS.Platform;
  arch?: string;
  log?: (line: string) => void;
  /** The Rust app's copy (see the file comment). */
  lean?: boolean;
  /** How long the lean copy may take (default five minutes). */
  stageLimitMs?: number;
}

/** The install's `resources` folder when this engine runs from a packaged install (`<resources>/repo` is its repo
 *  and `<resources>/runtimes` exists), else null (a source checkout: lanes run from it as before). */
export function installResources(repo: string = resolvedRepo().root): string | null {
  if (basename(repo).toLowerCase() !== "repo") return null;
  const resources = dirname(repo);
  return basename(resources).toLowerCase() === "resources" && existsSync(join(resources, "runtimes")) ? resources : null;
}

export class LaneRuntime {
  readonly resources: string;
  readonly root: string;
  readonly key: string;
  readonly #platform: NodeJS.Platform;
  readonly #arch: string;
  readonly #log: (line: string) => void;
  readonly lean: boolean;
  readonly #stageLimitMs: number;
  /** The install's holder as this engine found it; a copy's holder is used only when it is the same file. */
  readonly #holderSum: string | null;
  #ready: Promise<string | null> | null = null;
  #copying = false;

  constructor(o: LaneRuntimeOptions) {
    this.resources = o.resources;
    this.root = o.root;
    this.#platform = o.platform ?? process.platform;
    this.#arch = o.arch ?? process.arch;
    this.#log = o.log ?? ((l) => console.log(l));
    this.lean = o.lean ?? false;
    this.#stageLimitMs = o.stageLimitMs ?? STAGE_LIMIT_MS;
    this.key = this.#computeKey();
    this.#holderSum = sha256File(join(this.resources, "repo", "bin", `lucid-holder${this.#exe}`));
  }

  /** The runtime for this engine, or null when it does not run from a packaged install, has no data root, or
   *  LUCID_LANE_RUNTIME=install keeps held lanes on the install folder. */
  static forEngine(env: Record<string, string | undefined> = process.env, resources: string | null = installResources()): LaneRuntime | null {
    if (env.LUCID_LANE_RUNTIME === "install" || !env.LUCID_DATA_ROOT) return null;
    return resources ? new LaneRuntime({ resources, root: join(env.LUCID_DATA_ROOT, "lane-runtime"), lean: env.LUCID_LANE_RUNTIME === "lean" }) : null;
  }

  /** True while the holder is making this engine's copy from the install folder's files. */
  get copying(): boolean { return this.#copying; }

  get dir(): string { return join(this.root, this.key); }

  /** The executable suffix of the platform the copy is for (used by the plan, the key and the holder lookup). */
  get #exe(): string { return this.#platform === "win32" ? ".exe" : ""; }

  /** What a held lane runs, relative to `resources`: the directory trees and single files the copy carries. */
  #plan(): { dirs: string[]; files: string[] } {
    return {
      dirs: ["repo", this.#pythonDir],
      // P-SANDBOX.21 (ADR-0826): a contained held lane runs under the MXC executor, so the copy carries it too.
      files: [join("runtimes", `bun${this.#exe}`), ...(this.#platform === "win32" ? [join("mxc", `${this.#platform}-${this.#arch}`, "wxc-exec.exe")] : [])],
    };
  }

  /** The bundled Python tree, relative to `resources`. */
  get #pythonDir(): string { return join("runtimes", `python-${this.#platform}-${this.#arch}`); }

  /** Where the bundled Python's interpreter may sit, relative to `resources`, best first (desktop/runtime.ts
   *  bundledPython looks in the same places). */
  #pythonRels(): string[] {
    return this.#platform === "win32" ? [join(this.#pythonDir, "python.exe")]
      : ["python3", "python3.12", "python"].map((n) => join(this.#pythonDir, "bin", n));
  }

  /** Under `repo/bin` only the holder and the AppContainer helper (P-SANDBOX.21, a contained held lane runs under
   *  it) are copied: the rest are the IDE's own binaries (hundreds of MB). */
  #skip(rel: string): boolean {
    const bin = `repo${sep}bin${sep}`;
    return rel.startsWith(bin) && rel !== `${bin}lucid-holder${this.#exe}` && rel !== `${bin}lucid-appcontainer${this.#exe}`;
  }

  #computeKey(): string {
    // The app's version is the desktop package's (the repo root's package.json says 0.0.0).
    let version = "0";
    for (const rel of [join("repo", "desktop", "package.json"), join("repo", "package.json")]) {
      try {
        const pkg: unknown = JSON.parse(readFileSync(join(this.resources, rel), "utf8"));
        if (pkg && typeof pkg === "object" && "version" in pkg && typeof pkg.version === "string") { version = pkg.version; break; }
      } catch { /* not this one */ }
    }
    // `layout:2` (P-SANDBOX.21): copies made before the container grant and the sandbox runtimes are made again.
    const h = createHash("sha256").update(this.resources.toLowerCase()).update("layout:2\n");
    if (this.lean) h.update("lean\n"); // a lean copy and a full one never share a folder
    for (const rel of [join("repo", "package.json"), join("repo", "bin", `lucid-holder${this.#exe}`), join("repo", "node_modules", ".bin", `omp${this.#exe}`), join("runtimes", `bun${this.#exe}`), join("repo", "harness", "omp", "security_extension.ts")]) {
      try { const s = statSync(join(this.resources, rel)); h.update(`${rel}:${s.size}:${Math.round(s.mtimeMs)}\n`); } catch { h.update(`${rel}:-\n`); }
    }
    return `${version.replace(/[^A-Za-z0-9.+-]/g, "_")}-${h.digest("hex").slice(0, 10)}`;
  }

  /** The copy's folder once it is complete (made now when missing; one copy at a time), or null when it could not
   *  be made (the lane then runs from the install folder, as before, and says so in the log). `mayStart` false (an
   *  update is installing): a lean copy that is neither there nor under way is not started. A lean runtime looks
   *  again at every call: its copy is made late, and may be gone again. */
  prepare(mayStart = true): Promise<string | null> {
    if (!this.#ready && this.lean && !mayStart && !whole(this.dir)) return Promise.resolve(null);
    if (!this.#ready) {
      const made = (this.lean ? this.#stage() : this.#make()).catch((e) => {
        this.#log(`[fleet] lane runtime copy failed, held lanes run from the install folder: ${e instanceof Error ? e.message : String(e)}`);
        return null;
      }).then((dir) => {
        if (this.lean || dir === null) this.#ready = null; // a failed copy is tried again by the next lane
        return dir;
      });
      this.#ready = made;
    }
    return this.#ready;
  }

  /** The lean copy, made by the install's holder: it takes what the plan names and leaves out what no lane runs. */
  async #stage(): Promise<string> {
    const dest = this.dir;
    if (whole(dest)) return dest;
    this.#copying = true; // set before the first wait, so a commit made now counts this copy
    try {
      await mkdir(this.root, { recursive: true });
      await this.#grantContainers(this.root); // inherited by every copy made in it
      const { dirs, files } = this.#plan();
      const python = this.#pythonRels().find((rel) => existsSync(join(this.resources, rel)));
      const args = ["stage", "--from", this.resources, "--to", dest, ...dirs.flatMap((d) => ["--dir", d]), ...files.flatMap((f) => ["--file", f]), ...(python ? ["--python", python] : [])];
      const p = Bun.spawn([join(this.resources, "repo", "bin", `lucid-holder${this.#exe}`), ...args], { stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true });
      let late = false;
      const limit = setTimeout(() => { late = true; p.kill(9); }, this.#stageLimitMs);
      const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]).finally(() => clearTimeout(limit));
      if (late) throw new Error(`lucid-holder stage did not end within ${Math.round(this.#stageLimitMs / 1000)} s and was stopped`);
      if (code !== 0) throw new Error(err.trim().slice(-500) || `lucid-holder stage exit ${code}`);
      this.#log(`[fleet] lane runtime ${this.key}: ${out.trim()}`);
      return dest;
    } finally {
      this.#copying = false;
    }
  }

  async #make(): Promise<string> {
    const dest = this.dir;
    if (whole(dest)) return dest;
    await mkdir(this.root, { recursive: true });
    const partial = `${dest}.partial-${process.pid}`;
    await rm(partial, { recursive: true, force: true });
    await mkdir(partial, { recursive: true });
    await this.#grantContainers(partial);
    const started = Date.now();
    const files: string[] = [];
    const { dirs, files: single } = this.#plan();
    for (const d of dirs) if (existsSync(join(this.resources, d))) await this.#walk(d, files);
    for (const f of single) if (existsSync(join(this.resources, f))) files.push(f);
    let bytes = 0;
    for (let i = 0; i < files.length; i += COPY_PARALLEL) {
      await Promise.all(files.slice(i, i + COPY_PARALLEL).map(async (rel) => {
        const to = join(partial, rel);
        await mkdir(dirname(to), { recursive: true });
        await copyFile(join(this.resources, rel), to);
        bytes += (await stat(to)).size;
      }));
    }
    // P-HOLDER.3 (ADR-0606): the omp overlay naming the copy's Python (its final path: the folder is renamed below).
    const python = this.#pythonRels().find((rel) => existsSync(join(partial, rel)));
    if (python) await writeFile(join(partial, PYTHON_OVERLAY), pythonOverlayYaml(join(dest, python)));
    await writeFile(join(partial, COMPLETE), JSON.stringify({ key: this.key, from: this.resources, files: files.length, bytes, at: Date.now() }));
    await rm(dest, { recursive: true, force: true });
    // Windows: a scanner or the indexer briefly holds files it just saw written, and renaming their folder then fails
    // with EPERM/EACCES/EBUSY (measured: 1 in 30 copies on this workstation). That failure sent the lane back to the
    // install folder, the exact case the copy exists to avoid, so the rename waits it out instead.
    for (let attempt = 0; ; attempt++) {
      try { await rename(partial, dest); break; } catch (e) {
        const code = (e as NodeJS.ErrnoException).code;
        if (attempt >= RENAME_RETRIES || (code !== "EPERM" && code !== "EACCES" && code !== "EBUSY")) throw e;
        await Bun.sleep(RENAME_BACKOFF_MS * (attempt + 1));
      }
    }
    this.#log(`[fleet] lane runtime ${this.key}: ${files.length} files, ${Math.round(bytes / 1048576)} MB copied in ${Math.round((Date.now() - started) / 1000)} s`);
    return dest;
  }

  /** P-SANDBOX.21 (ADR-0826): on Windows, the copy's root gets the read-and-execute entry for ALL APPLICATION
   *  PACKAGES (S-1-15-2-1) that the installer puts on the install folder, inherited by every file copied in after.
   *  A container can then list the copy's folders: an MXC read-only grant opens files but cannot list folders,
   *  and bun lists folders to resolve modules, so a held lane could not start contained without it. A failure
   *  is logged and the copy is still made: that lane then fails its runtime probe and follows the main session's posture (lanePosture). */
  async #grantContainers(dir: string): Promise<void> {
    if (this.#platform !== "win32" || process.platform !== "win32") return;
    try {
      const p = Bun.spawn([system32Exe("icacls.exe"), dir, "/grant", "*S-1-15-2-1:(OI)(CI)(RX)"], { stdin: "ignore", stdout: "ignore", stderr: "pipe", windowsHide: true });
      const [err, code] = await Promise.all([new Response(p.stderr).text(), p.exited]);
      if (code !== 0) this.#log(`[fleet] lane runtime copy: the container read grant failed (icacls exit ${code}: ${err.trim().slice(0, 200)})`);
    } catch (e) {
      this.#log(`[fleet] lane runtime copy: the container read grant failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  /** Every file under `rel` the copy carries (links are followed: a linked file is copied as a file). */
  async #walk(rel: string, out: string[]): Promise<void> {
    for (const e of await readdir(join(this.resources, rel), { withFileTypes: true })) {
      const child = join(rel, e.name);
      if (this.#skip(child)) continue;
      let isDir = e.isDirectory(), isFile = e.isFile();
      if (e.isSymbolicLink()) {
        try { const s = await stat(join(this.resources, child)); isDir = s.isDirectory(); isFile = s.isFile(); } catch { continue; }
      }
      if (isDir) await this.#walk(child, out);
      else if (isFile) out.push(child);
    }
  }

  /** `p` in the copy `dir` when it lies under the install's resources and the copy has it, else `p` unchanged. */
  mapPath(p: string, dir: string): string {
    if (!this.#underInstall(p)) return p;
    const to = join(dir, p.slice(this.resources.length + 1));
    return existsSync(to) ? to : p;
  }

  /** A held lane's command, arguments and environment pointed at the copy `dir`: every argument and every entry of
   *  every path-list variable (PATH, LUCID_BUN_BIN, SCANNER_PYTHON...) that names something the copy has.
   *  P-HOLDER.3 (ADR-0606): and omp's Python kernel too. Unless the lane's own venv in `cwd` (or VIRTUAL_ENV /
   *  CONDA_PREFIX) would be picked first, omp would fall back to its managed ~/.omp/python-env, a venv that may be
   *  built on the install folder's Python; so the copy's overlay naming the copy's interpreter is appended to
   *  PI_CONFIG_FILES (omp loads every file listed there as a `--config` overlay). */
  map(dir: string, cmd: string, args: string[], env: Record<string, string | undefined>, cwd: string): { cmd: string; args: string[]; env: Record<string, string | undefined> } {
    const out: Record<string, string | undefined> = {};
    for (const [k, v] of Object.entries(env)) out[k] = v === undefined ? v : v.split(delimiter).map((s) => this.mapPath(s, dir)).join(delimiter);
    const overlay = join(dir, PYTHON_OVERLAY);
    if (existsSync(overlay) && !this.#ownVenv(cwd, out)) out.PI_CONFIG_FILES = out.PI_CONFIG_FILES ? `${out.PI_CONFIG_FILES}${delimiter}${overlay}` : overlay;
    return { cmd: this.mapPath(cmd, dir), args: args.map((a) => this.mapPath(a, dir)), env: out };
  }

  /** True when omp would run its kernel on a venv of the lane's own that does not live on the install folder's
   *  Python. omp's order (eval/py/runtime.ts enumeratePythonRuntimes): VIRTUAL_ENV, then CONDA_PREFIX, then
   *  `<cwd>/.venv`, then `<cwd>/venv`, used when its Scripts/python.exe (bin/python) exists. A venv whose
   *  pyvenv.cfg `home` is under the install folder pins it like the managed one, so it does not count. */
  #ownVenv(cwd: string, env: Record<string, string | undefined>): boolean {
    const venv = env.VIRTUAL_ENV || env.CONDA_PREFIX || [join(cwd, ".venv"), join(cwd, "venv")].find((d) => existsSync(d));
    if (!venv) return false;
    const win = this.#platform === "win32";
    if (!existsSync(join(venv, win ? "Scripts" : "bin", win ? "python.exe" : "python"))) return false;
    let home = "";
    try { home = /^\s*home\s*=\s*(.+?)\s*$/m.exec(readFileSync(join(venv, "pyvenv.cfg"), "utf8"))?.[1] ?? ""; } catch { /* no pyvenv.cfg */ }
    return !this.#underInstall(venv) && !this.#underInstall(home);
  }

  /** True when `p` lies under the install's resources folder (case-insensitively on Windows). */
  #underInstall(p: string): boolean {
    const prefix = this.resources + sep;
    return this.#platform === "win32" ? p.toLowerCase().startsWith(prefix.toLowerCase()) : p.startsWith(prefix);
  }

  /** The holder binary in the copy `dir`, or null when it has none or it is not the install's holder byte for
   *  byte (as this engine found the install's when it started). */
  holderIn(dir: string): string | null {
    const p = join(dir, "repo", "bin", `lucid-holder${this.#exe}`);
    return this.#holderSum !== null && sha256File(p) === this.#holderSum ? p : null;
  }

  /** Delete every copy that is not the current one and that no held lane uses (`inUse`: the keys held lanes'
   *  records name), and partial copies an earlier engine left. Returns the keys removed. A copy whose files are
   *  still open (a lane this engine did not know of) fails to delete and is tried again at the next start. A lean
   *  runtime also leaves the holder's lock and the copy another process is still making, takes a copy's marker
   *  away before anything else, and deletes without holding up the engine. */
  cleanup(inUse: ReadonlySet<string>): string[] {
    const removed: string[] = [];
    let names: string[] = [];
    try { names = readdirSync(this.root); } catch { return removed; }
    const kept = (e: unknown, n: string) => this.#log(`[fleet] lane runtime ${n} not removed yet: ${e instanceof Error ? e.message : String(e)}`);
    for (const n of names) {
      if (this.lean && n === STAGE_LOCK) continue;
      const partialOf = /^(.+)\.partial-(\d+)$/.exec(n);
      if (partialOf && (Number(partialOf[2]) === process.pid || (this.lean && running(Number(partialOf[2]))))) continue;
      if (!partialOf && (n === this.key || inUse.has(n))) continue;
      const path = join(this.root, n);
      try {
        if (this.lean) {
          // An interrupted removal leaves no copy that looks whole. Only a folder of its own has a marker to take.
          if (isFolder(path)) rmSync(join(path, COMPLETE), { force: true });
          void rm(path, { recursive: true, force: true }).catch((e) => kept(e, n));
        } else rmSync(path, { recursive: true, force: true });
        removed.push(n);
      } catch (e) {
        kept(e, n);
      }
    }
    return removed;
  }
}

/** True when a process has `pid` (one of another account counts). */
function running(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return (e as NodeJS.ErrnoException).code === "EPERM"; }
}
