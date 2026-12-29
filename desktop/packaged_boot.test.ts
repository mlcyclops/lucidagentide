// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/packaged_boot.test.ts — ADR-0177/0178: the packaged app must BOOT and its lazily-imported
// feature deps must LOAD under the packaging filter.
//
// Two shipped bricks taught two lessons:
//   v1.10.2: "!node_modules/**/*.md" stripped omp's prompt files; dev.ts newly imported
//            @oh-my-pi/pi-coding-agent at BOOT → the engine died before binding its port.
//   v1.10.3: the boot was saved by making that import lazy - but "!node_modules/@opentelemetry/**"
//            still broke the SAME import chain, so skill discovery shipped broken-but-QUIET.
// A first guard emulated exclusions with a Bun resolver plugin - which turned out NOT to intercept
// bare package specifiers (plugins see extension-routed loads, not node_modules bare resolution),
// so the package-subtree half of the filter was silently unenforced.
//
// This version is honest: it MATERIALIZES a filtered installation in a temp dir -
//   - every kept node_modules package is linked in (junction, or a directory symlink when the checkout is
//     on a network share - see linkDir; excluded packages are ABSENT),
//   - the in-process-imported @oh-my-pi packages are hardlink-copied and the filter's file-type
//     exclusions (*.md, *.map, *.d.ts) are ACTUALLY DELETED from the copy,
//   - the repo source files ship like extraResources ships them -
// then boots the REAL dev.ts from that tree and requires /api/health, and separately requires every
// lazily-imported feature dep to load. Filter/import collisions fail CI instead of bricking users.
// (Known boundary: file-type exclusions are materialized inside @oh-my-pi only - the packages this
// codebase imports in-process; named package exclusions are enforced everywhere.)

import { afterAll, expect, test } from "bun:test";
import { spawn } from "node:child_process";
import { copyFileSync, cpSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmdirSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const REPO = join(import.meta.dir, "..");

interface ResourceEntry { to?: string; filter?: string[] }
function repoFilter(): string[] {
  const pkg = JSON.parse(readFileSync(join(import.meta.dir, "package.json"), "utf8")) as { build?: { extraResources?: ResourceEntry[] } };
  const repo = (pkg.build?.extraResources ?? []).find((r) => r?.to === "repo");
  return repo?.filter ?? [];
}
const SUFFIXES = (ex: string[]) => ex.map((e) => /^!node_modules\/\*\*\/\*(\.[a-z.]+)$/.exec(e)?.[1]).filter((s): s is string => !!s);
const SUBTREES = (ex: string[]) => ex.map((e) => /^!node_modules\/([^*]+?)\/?\*\*$/.exec(e)?.[1]).filter((s): s is string => !!s);

/** Hardlink a tree (falls back to copy across filesystems), skipping files with excluded suffixes
 *  unless literally re-included - i.e. the packaging filter's file-type stripping, applied FOR REAL. */
function linkTreeFiltered(src: string, dst: string, dropSuffixes: string[], keep: Set<string>): void {
  mkdirSync(dst, { recursive: true });
  for (const e of readdirSync(src, { withFileTypes: true })) {
    const s = join(src, e.name), d = join(dst, e.name);
    if (e.isDirectory()) linkTreeFiltered(s, d, dropSuffixes, keep);
    else if (e.isFile() && (keep.has(s) || !dropSuffixes.some((suf) => e.name.endsWith(suf)))) {
      try { linkSync(s, d); } catch { copyFileSync(s, d); }
    }
  }
}

/** Link a kept package into the sim. On Windows a junction needs no privilege but can only target a LOCAL
 *  volume: for a checkout on a network share (a UNC path) it is created without error and resolves to
 *  nothing, so the sim silently had no node_modules (ADR-0178 amendment). Such a checkout gets a real
 *  directory symlink instead (Developer Mode or admin; local-to-remote evaluation is on by default), and a
 *  link that still does not resolve fails the build with the reason rather than as a missing module. */
let winLink: "junction" | "dir" = "junction";
function linkDir(target: string, path: string): void {
  if (process.platform !== "win32") return symlinkSync(target, path, "dir");
  if (winLink === "junction") {
    symlinkSync(target, path, "junction");
    if (existsSync(path)) return;
    rmdirSync(path); // a junction to a remote target: present, resolving to nothing
    winLink = "dir";
  }
  try { symlinkSync(target, path, "dir"); }
  catch (e) { throw new Error(`packaged_boot: the checkout ${REPO} is on a network share, which a junction cannot target, and a directory symlink needs Windows Developer Mode or an elevated shell (${String(e)}). Enable Developer Mode or run from a local-disk checkout.`); }
  if (!existsSync(path)) throw new Error(`packaged_boot: directory symlink ${path} -> ${target} does not resolve; a checkout on a network share needs local-to-remote symlink evaluation (fsutil behavior set SymlinkEvaluation L2R:1).`);
}

/** Copy the desktop repo sources the way the `to:"repo"` extraResources filter ships them: EVERY
 *  `desktop/**\/*.ts` (any depth), the whole `desktop/renderer/**`, and desktop/package.json - so a new
 *  desktop subdir the engine imports (v1.11.0 shipped `desktop/collab` and the filter's `desktop/*.ts` was
 *  depth-1 only, bricking boot) is present in the sim exactly as in the real package. Skips build-output. */
function copyDesktopSources(srcRoot: string, dstRoot: string, rel = ""): void {
  for (const e of readdirSync(join(srcRoot, rel), { withFileTypes: true })) {
    const r = rel ? `${rel}/${e.name}` : e.name;
    if (e.isDirectory()) {
      if (!rel && (e.name === "node_modules" || e.name === "release" || e.name === "dist")) continue;
      copyDesktopSources(srcRoot, dstRoot, r);
    } else if (e.isFile() && (e.name.endsWith(".ts") || r === "package.json" || r.startsWith("renderer/"))) {
      mkdirSync(join(dstRoot, rel), { recursive: true });
      cpSync(join(srcRoot, r), join(dstRoot, r));
    }
  }
}

/** Materialize the filtered install: repo sources + node_modules with the LIVE exclusions applied. */
function buildFilteredInstall(): string {
  const filter = repoFilter();
  const exclusions = filter.filter((f) => f.startsWith("!node_modules"));
  const suffixes = SUFFIXES(exclusions);
  // Literal `node_modules/<file>` entries (no glob): electron-builder applies the filter in order, so a
  // later positive entry re-includes a file an earlier `!node_modules/**/*.<ext>` prune dropped (#365).
  const reincluded = new Set(filter.filter((f) => f.startsWith("node_modules/") && !/[*?[{]/.test(f)).map((f) => join(REPO, f)));
  const subtrees = new Set(SUBTREES(exclusions).map((t) => t.replace(/\/$/, "")));
  const sim = mkdtempSync(join(tmpdir(), "lucid-pkg-guard-"));

  // Repo sources, the way extraResources ships them (the subset the engine needs to boot).
  cpSync(join(REPO, "package.json"), join(sim, "package.json"));
  copyDesktopSources(join(REPO, "desktop"), join(sim, "desktop")); // desktop/**/*.ts + renderer/** + package.json
  if (filter.includes("skills/**/*")) cpSync(join(REPO, "skills"), join(sim, "skills"), { recursive: true });
  // The owner table, which an engine reads before it listens (engine_owners.ts).
  const OWNERS = "docs/parity/engine-owners.json";
  if (filter.includes(OWNERS)) { mkdirSync(join(sim, "docs/parity"), { recursive: true }); cpSync(join(REPO, OWNERS), join(sim, OWNERS)); }
  for (const top of ["harness", "tools"]) cpSync(join(REPO, top), join(sim, top), { recursive: true });
  if (existsSync(join(REPO, "bin"))) cpSync(join(REPO, "bin"), join(sim, "bin"), { recursive: true });

  // node_modules: excluded packages are ABSENT; @oh-my-pi (imported in-process) is materialized
  // with the file-type exclusions really deleted; everything else links to the real install.
  const srcNM = join(REPO, "node_modules"), dstNM = join(sim, "node_modules");
  mkdirSync(dstNM);
  for (const e of readdirSync(srcNM, { withFileTypes: true })) {
    if (!e.isDirectory() && !e.isSymbolicLink()) continue;
    if (subtrees.has(e.name)) continue; // e.g. .bin, onnxruntime-node, date-fns, @opentelemetry (whole scope)
    const src = join(srcNM, e.name), dst = join(dstNM, e.name);
    if (e.name.startsWith("@")) {
      mkdirSync(dst);
      for (const m of readdirSync(src, { withFileTypes: true })) {
        const full = `${e.name}/${m.name}`;
        if (subtrees.has(full)) continue;
        if (e.name === "@oh-my-pi") linkTreeFiltered(join(src, m.name), join(dst, m.name), suffixes, reincluded);
        else linkDir(join(src, m.name), join(dst, m.name));
      }
    } else {
      linkDir(src, dst);
    }
  }
  return sim;
}

const SIM = buildFilteredInstall();
test("comparison-shopping skills and every resource survive the packaged layout on default and mac builds", () => {
  const root = "skills/builtin/comparison-shopping";
  for (const name of ["comparison-report", "cross-retailer-compare", "amazon-cart-recovery", "price-watch-schedule"]) {
    expect(existsSync(join(SIM, root, name, name, "SKILL.md"))).toBe(true);
    expect(existsSync(join(SIM, root, name, name, "references"))).toBe(true);
  }
  for (const file of ["generate-report.mjs", "lint-report.mjs", "check-links.mjs", "open-report.mjs", "run-script.sh"]) expect(existsSync(join(SIM, root, "comparison-report", "comparison-report", "scripts", file))).toBe(true);
  expect(existsSync(join(SIM, root, "comparison-report", "comparison-report", "assets", "report-template.html"))).toBe(true);
  expect(existsSync(join(SIM, root, "comparison-report", "comparison-report", "references", "example-data.json"))).toBe(true);
  expect(existsSync(join(SIM, root, "SOURCES.md"))).toBe(true);
  const pkg = JSON.parse(readFileSync(join(REPO, "desktop", "package.json"), "utf8"));
  expect(repoFilter()).toContain("skills/**/*");
  // The repo entry above copies skills on every platform, mac included (electron-builder merges the platform's
  // extraResources with the common ones). A second mac entry to repo/skills copies every file twice, and the
  // v2.7.2-beta.3 mac build failed on it with EEXIST while hard-linking skills/builtin/comparison-shopping/SOURCES.md.
  expect(pkg.build.mac.extraResources.some((r: ResourceEntry) => r.to === "repo/skills" || r.to.startsWith("repo/skills/"))).toBe(false);
});
afterAll(() => { try { rmSync(SIM, { recursive: true, force: true }); } catch { /* temp dir; best-effort */ } });

// The booted engine gets a data root of its own and no inherited LUCID_* variable, as on a clean CI runner. Run from
// inside the IDE, the inherited LUCID_DATA_ROOT is the user's real userData: an engine of another version booted
// there ran the dev-to-release cleanup (ADR-0542) and deleted the user's installed plugins.
const SIM_ENV: Record<string, string | undefined> = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^LUCID_/i.test(k)));
SIM_ENV.LUCID_DATA_ROOT = join(SIM, "data");
mkdirSync(SIM_ENV.LUCID_DATA_ROOT);

async function runInSim(args: string[], waitPort?: number): Promise<{ ok: boolean; out: string; exit: number | null }> {
  const child = spawn(process.execPath, args, { cwd: SIM, env: { ...SIM_ENV, ...(waitPort ? { PORT: String(waitPort) } : {}) }, stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  child.stdout?.on("data", (d) => { out += String(d); });
  child.stderr?.on("data", (d) => { out += String(d); });
  if (waitPort) {
    try {
      const deadline = Date.now() + 30_000;
      let up = false;
      while (Date.now() < deadline && !up && child.exitCode === null) {
        try { up = (await fetch(`http://localhost:${waitPort}/api/health`)).ok; }
        catch { await new Promise((r) => setTimeout(r, 300)); }
      }
      return { ok: up, out, exit: child.exitCode };
    } finally { try { child.kill(); } catch { /* gone */ } }
  }
  const exit = await new Promise<number | null>((res) => child.on("close", res));
  return { ok: exit === 0, out, exit };
}

test("the engine boots from a REAL filtered install (packaging exclusions materialized)", async () => {
  const port = 5400 + Math.floor(Math.random() * 400);
  const r = await runInSim(["desktop/dev.ts"], port);
  if (!r.ok) throw new Error(`engine did not boot from the filtered install (exit=${r.exit}). Output:\n${r.out.slice(-2000)}`);
  expect(r.ok).toBe(true);
}, 90_000);

// Deps that features import LAZILY (so a boot test alone cannot see them). Add every lazily-imported
// node_modules dep here - if packaging strips something it needs, the feature ships broken-but-quiet.
const LAZY_FEATURE_DEPS = [
  "@oh-my-pi/pi-coding-agent", // skills_data.discoverRaw - the Skills directory's discovery
];

test("lazily-imported feature deps load from the filtered install (no broken-but-quiet features)", async () => {
  const probe = LAZY_FEATURE_DEPS.map((d) =>
    `await import(${JSON.stringify(d)}).then(() => console.log("LOADED ${d}")).catch((e) => { console.error("FAILED ${d}:", String(e && e.message).slice(0, 220)); process.exitCode = 1; });`).join("\n");
  const r = await runInSim(["-e", probe]);
  if (!r.ok) throw new Error(`a lazy feature dep cannot load from the filtered install - its feature would ship broken-but-quiet:\n${r.out.slice(-1500)}`);
  expect(r.ok).toBe(true);
}, 90_000);

// #365: omp imports some `.d.ts` files as TEXT (`with { type: "text" }`), so they are runtime assets the
// blanket `!node_modules/**/*.d.ts` prune must not drop, or compile-engine from an installed tree fails.
// Discovered from source, so an omp bump that adds or moves one fails here instead of in the installer.
test("every .d.ts omp imports as text survives the packaging filter", async () => {
  const textImport = /from\s+["']([^"']+\.d\.ts)["']\s+with\s*\{\s*type:\s*["']text["']\s*\}/g;
  const assets: string[] = [];
  let scanned = 0;
  for await (const f of new Bun.Glob("@oh-my-pi/*/src/**/*.ts").scan({ cwd: join(REPO, "node_modules"), followSymlinks: true })) {
    if (f.endsWith(".d.ts")) continue;
    scanned++;
    const src = readFileSync(join(REPO, "node_modules", f), "utf8");
    for (const m of src.matchAll(textImport)) assets.push(join("node_modules", dirname(f), m[1]));
  }
  // P-MODEL.10 (ADR-pending): omp 18.18.6 imports no `.d.ts` as text any more (the eval preludes now
  // import their `.md` docs instead), so an empty asset list is legitimate; the sanity check is that the
  // scan still reached omp's sources at all.
  expect(scanned).toBeGreaterThan(0);
  expect(assets.filter((a) => !existsSync(join(SIM, a)))).toEqual([]);
}, 30_000);
