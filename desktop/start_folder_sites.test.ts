// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/start_folder_sites.test.ts - ADR-0858: every place LUCID starts omp or bun goes through desktop/start_folder.ts,
// and every program LUCID compiles with `bun build --compile` reads no `.env` or `bunfig.toml` where it is started.

import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const REPO = join(import.meta.dir, "..");

function tracked(...dirs: string[]): string[] {
  const out = Bun.spawnSync(["git", "-C", REPO, "ls-files", ...dirs]).stdout;
  return new TextDecoder().decode(out).split("\n").filter(Boolean);
}

/** Folders and files that start bun only from LUCID's own repository, never from a user's folder. */
const EXCEPTIONS: { path: RegExp; reason: string }[] = [
  { path: /(^|\/)scripts\//, reason: "demos and probes a developer runs from LUCID's repository" },
  { path: /\.test\.ts$|(^|\/)fixtures?(\/|\.ts$)/, reason: "tests and their fixtures" },
  { path: /^tools\/(build_[^/]+|typecheck|metrics\/[^/]+)\.ts$/, reason: "build tools run in LUCID's repository" },
  { path: /^desktop\/addon_seam\.ts$/, reason: "an add-on's program starts in the add-on's own folder, whose files are its code" },
  { path: /^harness\/omp\/gate_probe\//, reason: "the gate probe a developer runs from LUCID's repository, in temporary folders it creates" },
  { path: /^harness\/mcp\/testing\//, reason: "stand-ins for omp that tests start" },
];

const CALL = /\b(Bun\.spawnSync|Bun\.spawn|spawnSync|spawn|execFileSync|execFile)\(/g;
const OMP = /\bompBin\(|\bOMP\b/;
const BUN = /process\.execPath|\bbunBin\b|\bBUN\b|requireProgram\("bun"\)|findBun\(|"bun"/;
const THROUGH = /lucidStart\(|bunFlags\(/;
/** A start whose folder is named and is LUCID's own repository. */
const IN_REPO = /cwd:\s*(?:[\w?.]+\s*\?\?\s*)?(repo|REPO|REPO_DIR|DESKTOP|repoRoot)\b/;

function starts(): { site: string; stmt: string; omp: boolean }[] {
  const found: { site: string; stmt: string; omp: boolean }[] = [];
  for (const f of tracked("desktop", "harness", "tools")) {
    if (!/\.(ts|mjs|js)$/.test(f) || f === "desktop/start_folder.ts" || EXCEPTIONS.some((e) => e.path.test(f))) continue;
    const src = readFileSync(join(REPO, f), "utf8");
    for (const m of src.matchAll(CALL)) {
      const stmt = src.slice(m.index!, m.index! + 600).split(/;\s*\n/)[0]!;
      const omp = OMP.test(stmt);
      if (!omp && !BUN.test(stmt)) continue;
      found.push({ site: `${f}:${src.slice(0, m.index).split("\n").length}`, stmt, omp });
    }
  }
  return found;
}

/** Starts whose program is a variable, so the scan above cannot tell that they start omp or bun. Each is pinned to the
 *  helper it must use: [file, where the start is, what the start must contain]. */
const PINNED: [string, RegExp, RegExp][] = [
  ["desktop/acp.ts", /this\.proc = spawn\(this\.cmd/, /this\.launch\(\)/], // main chat, lanes, utility session
  ["desktop/acp.ts", /this\.attachHeld\(await launch\(/, /^/], // lanes under the holder: checked below with its block
  ["desktop/acp.ts", /private launch\(\)/, /lucidStart\(/],
  ["desktop/acp_backend.ts", /Bun\.spawn\(\[plan\.cmd, \.\.\.plan\.args\]/, /lucidStart\(/], // the contained runtime probe
  ["desktop/acp_backend.ts", /this\.resolveSandboxPlan\(\[?ompArgv/, /inWorkspace\(/], // main chat
  ["desktop/browser_relay_host.ts", /Bun\.spawn\(argv,/, /lucidStart\(/],
  ["desktop/main.ts", /spawn\(engineSpec\.cmd/, /startEnv\(/], // the engine
  ["harness/launcher/herd_cli.ts", /spawn\(plan\.cmd/, /bunFlags\(/],
  ["harness/launcher/lucid_acp.ts", /o\.spawnFn\(d\.plan\.cmd/, /start\.cwd/], // `lucid acp` and `lucid tui`
  ["harness/launcher/lucid_acp.ts", /argv = \[\.\.\.ompSessionLaunch\(o\.omp/, /inWorkspace\(/],
  ["harness/mcp/acp_client.ts", /cwd: this\.conn\.cwd \?\? [^,\n]+,[^\n]*\n\s+env:/, /startFolder\(/],
  ["harness/launcher/lucid_acp.ts", /nodeSpawn\(bunBin/, /bunFlags\(\), "--preload", [^\]]*"dotenv_read\.ts"/], // `lucid kb` loads omp's packages in the user's folder
];

describe("starts of omp and bun (ADR-0858)", () => {
  test("each start with a variable program uses start_folder.ts", () => {
    const bad: string[] = [];
    for (const [file, where, must] of PINNED) {
      const src = readFileSync(join(REPO, file), "utf8");
      const m = where.exec(src);
      if (!m) { bad.push(`${file}: ${where.source} not found`); continue; }
      if (!must.test(src.slice(m.index, m.index + 700).split(/;\s*\n/)[0]!)) bad.push(`${file}:${src.slice(0, m.index).split("\n").length} lacks ${must.source}`);
    }
    // startHeld hands its launcher the folder and environment of this.launch(), not the workspace.
    const acp = readFileSync(join(REPO, "desktop/acp.ts"), "utf8");
    const held = /async startHeld\([^]*?\n  \}\n/.exec(acp)?.[0] ?? "";
    if (!/this\.launch\(\)/.test(held)) bad.push("desktop/acp.ts startHeld lacks this.launch()");
    expect(bad).toEqual([]);
  });

  test("every start of omp names the session's folder and starts in LUCID's start folder", () => {
    // `auth-broker` and `--version` work on no folder; every other start names one.
    const folderless = /"auth-broker"|"--version"/;
    const bad = starts().filter((s) => s.omp && !(/lucidStart\(/.test(s.stmt) && (folderless.test(s.stmt) || /inWorkspace\(/.test(s.stmt)))).map((s) => s.site);
    expect(bad).toEqual([]);
  });

  test("every start of bun goes through start_folder.ts or starts in LUCID's own repository", () => {
    const bad = starts().filter((s) => !s.omp && !THROUGH.test(s.stmt) && !IN_REPO.test(s.stmt)).map((s) => s.site);
    expect(bad).toEqual([]);
  });
});

describe("compiled programs (ADR-0858)", () => {
  const FLAGS = ["--no-compile-autoload-dotenv", "--no-compile-autoload-bunfig"];

  test("every `bun build --compile` in package.json, the Makefile and desktop/build reads no .env or bunfig.toml", () => {
    const lines: { site: string; text: string }[] = [];
    const pkg = JSON.parse(readFileSync(join(REPO, "desktop", "package.json"), "utf8")) as { scripts: Record<string, string> };
    for (const [name, cmd] of Object.entries(pkg.scripts)) for (const part of cmd.split("&&")) if (/--compile\b/.test(part)) lines.push({ site: `desktop/package.json ${name}`, text: part });
    readFileSync(join(REPO, "Makefile"), "utf8").split("\n").forEach((l, i) => { if (/^\t.*\bbuild\b.*--compile\b/.test(l)) lines.push({ site: `Makefile:${i + 1}`, text: l }); });
    for (const f of tracked("desktop/build").filter((p) => /\.(ts|mjs|cjs)$/.test(p))) {
      const src = readFileSync(join(REPO, f), "utf8");
      const spread = [...src.matchAll(/const (\w+) = \[([^\]]*)\]/g)].filter((m) => FLAGS.every((fl) => m[2]!.includes(fl))).map((m) => `...${m[1]}`);
      src.split("\n").forEach((l, i) => {
        if (!/"--compile"/.test(l)) return;
        lines.push({ site: `${f}:${i + 1}`, text: spread.some((s) => l.includes(s)) ? `${l} ${FLAGS.join(" ")}` : l });
      });
    }
    expect(lines.length).toBeGreaterThanOrEqual(5);
    expect(lines.filter((l) => !FLAGS.every((fl) => l.text.includes(fl))).map((l) => l.site)).toEqual([]);
  });
});
