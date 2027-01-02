// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Increment P-RELEASE.10 - a signed Windows build leaves no unsigned PE image behind, and keeps every
// vendor's signature it already had (ADR-0870).
//
// The bug: on a PC with Smart App Control on, LUCID could not start its agent ("Failed to load pi_natives
// native addon for win32-x64"). The app, omp.exe and bun.exe were signed by TECHLEAD 187 LLC, but
// pi_natives.win32-x64.node was not: electron-builder signs only .exe (WinPackager.shouldSignFile), and
// Smart App Control blocks an unsigned image a signed exe loads. Re-signing everything is not the fix:
// re-signing Microsoft's MXC files is how issue #735 broke MXC, so files that came validly signed stay
// as they are and only unsigned ones get our signature.
//
//   1. Both Windows configs, resolved through electron-builder's OWN getConfig: with a signer (Azure or
//      the .pfx) they carry the signUnsignedImages afterSign hook; without one, nothing. electron-builder's
//      own shouldSignFile still says no to pi_natives: without the hook it ships unsigned (the bug).
//   2. The hook, run for real (Windows: Get-AuthenticodeSignature) over a staged win-unpacked holding real
//      files: unsigned addon, .pyd and DLL are handed to the signer; Microsoft's vcruntime140.dll and
//      d3dcompiler_47.dll and the PSF's zlib1.dll are not, byte for byte; resources/mxc is never looked at.
//   3. Every PE image ("MZ") in the trees the Windows build packs has an extension the hook covers.
//   4. CI's verify-win-signatures.ps1 fails on an unsigned addon and on an MXC file not signed by
//      Microsoft, and names both.
//
// Run with: bun run desktop/scripts/demo_p_release_10.ts

import { spawnSync } from "node:child_process";
import { closeSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, extname, join, relative } from "node:path";

const DESKTOP = join(import.meta.dir, "..");
const REPO = join(DESKTOP, "..");
const desktopRequire = createRequire(join(DESKTOP, "package.json"));
const signing = desktopRequire("./build/win-signing.cjs") as {
  SIGNED_PE_EXTENSIONS: readonly string[];
  signUnsignedImages: (ctx: unknown) => Promise<{ signed: string[]; kept: string[] }>;
};

function assert(cond: unknown, msg: string): void {
  if (!cond) { console.error("  \u2717 " + msg); process.exit(1); }
  console.log("  \u2713 " + msg);
}

function isPe(p: string): boolean {
  const b = Buffer.alloc(2);
  const fd = openSync(p, "r");
  try { return readSync(fd, b, 0, 2, 0) === 2 && b[0] === 0x4d && b[1] === 0x5a; } finally { closeSync(fd); }
}

function walkPe(dir: string, out: string[]): void {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) walkPe(p, out);
    else if (e.isFile() && isPe(p)) out.push(p);
  }
}

// The Windows build's PE-bearing trees: the bundled runtimes, whisper.cpp, the repo's bin/ (compiled
// launchers and the pi_natives copy beside them) and the win32 native packages in node_modules.
function shippedTrees(): string[] {
  const nm = join(REPO, "node_modules");
  const native = existsSync(nm)
    ? readdirSync(nm).flatMap((n) => (n.startsWith("@") ? readdirSync(join(nm, n)).map((m) => `${n}/${m}`) : [n]))
        .filter((n) => /win32/.test(n) && !n.startsWith("@typescript/"))
        .map((n) => join(nm, n))
    : [];
  return [join(DESKTOP, "runtimes"), join(DESKTOP, "whisper"), join(REPO, "bin"), ...native].filter((d) => existsSync(d));
}

interface Decision { afterSign: string | null; signExts: unknown; shouldSign: boolean }

// electron-builder's getConfig and WinPackager.shouldSignFile, run where electron-builder runs (Node).
function decide(configFile: string, env: Record<string, string>, file: string): Decision {
  const electron = desktopRequire("electron") as string;
  const code = `
    const { getConfig } = require("app-builder-lib/out/util/config/config.js");
    require("app-builder-lib"); // the index first: loading winPackager.js alone trips a require cycle
    const { WinPackager } = require("app-builder-lib/out/winPackager.js");
    getConfig(process.cwd(), ${JSON.stringify(configFile)}, null).then((c) => {
      const win = c.win || {};
      process.stdout.write("\\n@@" + JSON.stringify({
        afterSign: typeof c.afterSign === "function" ? c.afterSign.name : null,
        signExts: win.signExts || null,
        shouldSign: WinPackager.prototype.shouldSignFile.call({ platformSpecificBuildOptions: win }, ${JSON.stringify(file)}),
      }));
    }).catch((e) => { console.error(String(e && e.message || e)); process.exit(1); });`;
  const clean: Record<string, string | undefined> = { ...process.env, ELECTRON_RUN_AS_NODE: "1" };
  delete clean.LUCID_WIN_AZURE_SIGN;
  delete clean.LUCID_RELEASE_RUN;
  delete clean.CSC_LINK;
  const r = spawnSync(electron, ["-e", code], { cwd: DESKTOP, env: { ...clean, ...env }, encoding: "utf8" });
  const marker = r.stdout.lastIndexOf("@@");
  if (r.status !== 0 || marker < 0) throw new Error(`getConfig(${configFile}) failed: ${r.stderr}`);
  return JSON.parse(r.stdout.slice(marker + 2)) as Decision;
}

const PI = "resources/repo/node_modules/@oh-my-pi/pi-natives-win32-x64/pi_natives.win32-x64.node";

console.log("\n[1] electron-builder's own config: the hook is on exactly when a signer is");
for (const file of ["build/electron-builder.win.cjs", "build/electron-builder.creator.cjs"]) {
  for (const [label, env] of [["Azure", { LUCID_WIN_AZURE_SIGN: "1" }], [".pfx", { CSC_LINK: "x.pfx" }]] as const) {
    const d = decide(file, env, PI);
    assert(d.afterSign === "signUnsignedImages" && d.signExts === null, `${file} (${label}): afterSign = signUnsignedImages, no blanket signExts`);
    assert(!d.shouldSign, `${file} (${label}): electron-builder alone would not sign ${PI.split("/").pop()} (the reported bug); the hook does`);
  }
  const off = decide(file, {}, PI);
  assert(off.afterSign === null, `${file} (no signer): a secretless test build has no hook (nothing to sign with)`);
}

const ROOT_FILES = {
  unsignedDll: join(DESKTOP, "runtimes", "python-win32-x64", "DLLs", "libffi-8.dll"),
  unsignedPyd: join(DESKTOP, "runtimes", "python-win32-x64", "DLLs", "_ssl.pyd"),
  vcruntime: join(DESKTOP, "runtimes", "python-win32-x64", "vcruntime140.dll"),
  zlib: join(DESKTOP, "runtimes", "python-win32-x64", "DLLs", "zlib1.dll"),
  d3d: join(DESKTOP, "node_modules", "electron", "dist", "d3dcompiler_47.dll"),
};

console.log("\n[2] The afterSign hook over a staged win-unpacked of real files");
if (process.platform !== "win32" || !Object.values(ROOT_FILES).every(existsSync)) {
  console.log("  - needs Windows with fetched runtimes and Electron (Get-AuthenticodeSignature); skipped");
} else {
  const dir = mkdtempSync(join(tmpdir(), "p-release-10-hook-"));
  try {
    const out = join(dir, "win-unpacked");
    const stage = (src: string, rel: string): string => {
      const dst = join(out, ...rel.split("/"));
      mkdirSync(dirname(dst), { recursive: true });
      copyFileSync(src, dst);
      return dst;
    };
    // An unsigned real PE stands in for pi_natives (this machine's npm copy may carry its vendor's signature).
    const pi = stage(ROOT_FILES.unsignedDll, PI);
    const pyd = stage(ROOT_FILES.unsignedPyd, "resources/runtimes/python-win32-x64/DLLs/_ssl.pyd");
    const ffmpeg = stage(ROOT_FILES.unsignedDll, "ffmpeg.dll");
    const vc = stage(ROOT_FILES.vcruntime, "resources/runtimes/python-win32-x64/vcruntime140.dll");
    const zlib = stage(ROOT_FILES.zlib, "resources/runtimes/python-win32-x64/DLLs/zlib1.dll");
    const d3d = stage(ROOT_FILES.d3d, "d3dcompiler_47.dll");
    const mxc = stage(ROOT_FILES.unsignedDll, "resources/mxc/x64/mxc_ffi.dll");
    const before = new Map([vc, zlib, d3d, mxc].map((f) => [f, readFileSync(f)]));
    const handed: string[] = [];
    const packager = { sign: async (f: string) => { handed.push(f); return true; } };
    const r = await signing.signUnsignedImages({ electronPlatformName: "win32", appOutDir: out, packager });
    const rel = (fs: string[]) => fs.map((f) => relative(out, f).replace(/\\/g, "/")).sort();
    assert(JSON.stringify(rel(handed)) === JSON.stringify(rel([pi, pyd, ffmpeg])), `signed exactly the unsigned images: ${rel(handed).join(", ")}`);
    assert(JSON.stringify(rel(r.kept)) === JSON.stringify(rel([vc, zlib, d3d])), `kept the vendor-signed ones as shipped: ${rel(r.kept).join(", ")}`);
    assert([...before].every(([f, b]) => readFileSync(f).equals(b)), "Microsoft's and the PSF's files are byte for byte what they shipped");
    assert(!handed.includes(mxc) && !r.kept.includes(mxc), "resources/mxc is never examined or signed, even an unsigned file there (#735)");
    const mac = await signing.signUnsignedImages({ electronPlatformName: "darwin", appOutDir: out, packager });
    assert(mac.signed.length === 0 && handed.length === 3, "on a macOS pack (Creator loads this config on every runner) the hook does nothing");
    let refused = "";
    try {
      await signing.signUnsignedImages({ electronPlatformName: "win32", appOutDir: out, packager: { sign: async () => false } });
    } catch (e) { refused = String((e as Error).message); }
    assert(refused.includes("was not signed"), "a signer that does not sign fails the build");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

console.log("\n[3] Every PE image in the packed Windows trees has an extension the hook or electron-builder covers");
const trees = shippedTrees();
const shipped: string[] = [];
for (const t of trees) walkPe(t, shipped);
if (!shipped.length) {
  console.log("  - no Windows runtimes in this checkout (fetch-runtimes runs on the Windows runner); skipped");
} else {
  const covered = new Set([".exe", ...signing.SIGNED_PE_EXTENSIONS]);
  const byExt = new Map<string, number>();
  for (const p of shipped) byExt.set(extname(p).toLowerCase(), (byExt.get(extname(p).toLowerCase()) ?? 0) + 1);
  const stray = shipped.filter((p) => !covered.has(extname(p).toLowerCase()));
  assert(stray.length === 0, `${shipped.length} PE images (${[...byExt].map(([e, n]) => `${n} ${e}`).join(", ")}) in ${trees.length} trees, none outside .exe + ${signing.SIGNED_PE_EXTENSIONS.join(" ")}${stray.length ? `; stray: ${stray.slice(0, 5).join(", ")}` : ""}`);
}

console.log("\n[4] CI's verify-win-signatures.ps1 fails on an unsigned addon and on a re-signed MXC file");
if (process.platform !== "win32" || !existsSync(ROOT_FILES.zlib)) {
  console.log("  - needs Windows (Get-AuthenticodeSignature) and the fetched Python runtime; skipped");
} else {
  const shell = spawnSync("pwsh", ["-NoProfile", "-Command", "1"]).status === 0 ? "pwsh" : "powershell.exe";
  const dir = mkdtempSync(join(tmpdir(), "p-release-10-"));
  try {
    const rel = join(dir, "release");
    const unpacked = join(rel, "win-unpacked");
    const addonDir = join(unpacked, ...dirname(PI).split("/"));
    mkdirSync(addonDir, { recursive: true });
    mkdirSync(join(unpacked, "resources", "mxc"), { recursive: true });
    const stub = Buffer.concat([Buffer.from("MZ"), Buffer.alloc(254)]);
    writeFileSync(join(rel, "LucidAgent-Setup.exe"), stub);
    writeFileSync(join(unpacked, "Lucid Agent.exe"), stub);
    writeFileSync(join(addonDir, "pi_natives.win32-x64.node"), stub);
    copyFileSync(ROOT_FILES.zlib, join(unpacked, "resources", "mxc", "wxc-exec.dll")); // valid, but not Microsoft's
    copyFileSync(ROOT_FILES.vcruntime, join(unpacked, "vcruntime140.dll")); // Microsoft's, kept: passes
    const r = spawnSync(shell, ["-NoProfile", "-NonInteractive", "-File", join(DESKTOP, "..", "native", "packaging", "windows", "verify-win-signatures.ps1"), "-ReleaseDir", rel, "-InstallerExtensions", ".exe"], { encoding: "utf8" });
    const lines = `${r.stdout}\n${r.stderr}`.split(/\r?\n/);
    const named = (tail: string) => lines.find((l) => l.trimEnd().endsWith(tail))?.trim() ?? "";
    assert(r.status !== 0, `the gate exits non-zero (${r.status})`);
    assert(named("pi_natives.win32-x64.node").includes("<none>"), `names the unsigned addon: "${named("pi_natives.win32-x64.node")}"`);
    assert(named("wxc-exec.dll").includes("Python Software Foundation"), `names the MXC file whose signer is not Microsoft: "${named("wxc-exec.dll")}"`);
    assert(!named("vcruntime140.dll"), "passes Microsoft's own vcruntime140.dll as shipped");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

console.log("\nP-RELEASE.10 demo: PASS");
