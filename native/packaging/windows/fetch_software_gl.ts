// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Fetches Mesa's OpenGL in software for the Windows package: `bun native/packaging/windows/fetch_software_gl.ts <folder>`.
// The app loads it only on a Windows without OpenGL 2 (crates/lucid-app/src/software_gl.rs). The archive is checked
// against the hash below before anything is taken out of it.

import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const VERSION = "26.3.2";
const SHA256 = "c84f03ab5732298821e9d72c9d459f5301a1f1a98ce9a195f0e5fabfc8056d08";
const URL = `https://github.com/pal1000/mesa-dist-win/releases/download/${VERSION}/mesa3d-${VERSION}-release-msvc.7z`;
const FILES = ["opengl32.dll", "libgallium_wgl.dll"];

const out = resolve(process.argv[2] ?? "bin/software-gl");
const work = mkdtempSync(join(tmpdir(), "software-gl-"));
try {
  const res = await fetch(URL);
  if (!res.ok) throw new Error(`${URL}: ${res.status}`);
  const bytes = new Uint8Array(await res.arrayBuffer());
  const have = createHash("sha256").update(bytes).digest("hex");
  if (have !== SHA256) throw new Error(`${URL}: sha256 is ${have}, not ${SHA256}`);
  const archive = join(work, "mesa.7z");
  await Bun.write(archive, bytes);
  // Windows brings a tar that reads 7z archives; the one of Git for Windows does not.
  const tar = process.platform === "win32" ? join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "bsdtar";
  const done = Bun.spawnSync([tar, "-xf", archive, "-C", work, ...FILES.map((f) => `x64/${f}`)], { stderr: "inherit" });
  if (!done.success) throw new Error(`${tar} ended with ${done.exitCode}`);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  for (const f of FILES) copyFileSync(join(work, "x64", f), join(out, f));
  copyFileSync(join(import.meta.dir, "software-gl-license.txt"), join(out, "LICENSE.txt"));
  console.log(`Mesa ${VERSION} in ${out}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
