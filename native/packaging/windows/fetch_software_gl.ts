// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Fetches Mesa's OpenGL in software for the Windows package: `bun native/packaging/windows/fetch_software_gl.ts <folder>`.
// The app loads it only on a Windows without OpenGL 2 (crates/lucid-app/src/software_gl.rs). What is fetched is checked
// against the hashes below before it is used.

import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const VERSION = "26.3.2";
const SHA256 = "c84f03ab5732298821e9d72c9d459f5301a1f1a98ce9a195f0e5fabfc8056d08";
const URL = `https://github.com/pal1000/mesa-dist-win/releases/download/${VERSION}/mesa3d-${VERSION}-release-msvc.7z`;
// 7-Zip's own small unpacker, the same file at 7-zip.org: the tar of Windows Server 2022 cannot read this archive.
const UNPACKER_URL = "https://github.com/ip7z/7zip/releases/download/26.04/7zr.exe";
const UNPACKER_SHA256 = "256feca8e274e5da655e2a284fabafd9f554365eb164862089dacd4e8276d282";
const FILES = ["opengl32.dll", "libgallium_wgl.dll"];

async function fetched(url: string, sha256: string): Promise<Uint8Array> {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: ${res.status}`);
  const bytes = new Uint8Array(await res.arrayBuffer());
  const have = createHash("sha256").update(bytes).digest("hex");
  if (have !== sha256) throw new Error(`${url}: sha256 is ${have}, not ${sha256}`);
  return bytes;
}

const out = resolve(process.argv[2] ?? "bin/software-gl");
const work = mkdtempSync(join(tmpdir(), "software-gl-"));
try {
  const archive = join(work, "mesa.7z");
  await Bun.write(archive, await fetched(URL, SHA256));
  const wanted = FILES.map((f) => `x64/${f}`);
  let unpack = ["bsdtar", "-xf", archive, "-C", work, ...wanted];
  if (process.platform === "win32") {
    const unpacker = join(work, "7zr.exe");
    await Bun.write(unpacker, await fetched(UNPACKER_URL, UNPACKER_SHA256));
    unpack = [unpacker, "x", archive, `-o${work}`, "-y", "-bso0", "-bsp0", ...wanted];
  }
  const done = Bun.spawnSync(unpack, { stderr: "inherit" });
  if (!done.success) throw new Error(`${unpack[0]} ended with ${done.exitCode}`);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  for (const f of FILES) copyFileSync(join(work, "x64", f), join(out, f));
  copyFileSync(join(import.meta.dir, "software-gl-license.txt"), join(out, "LICENSE.txt"));
  console.log(`Mesa ${VERSION} in ${out}`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
