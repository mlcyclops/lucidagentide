// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The private browser of the old side: Chrome for Testing headless shell, Inter (the old app's `--font`) and egui's
// bundled Hack and Noto Emoji (what the Rust app draws monospace and emoji with), all under one cache directory and
// seen through a private fontconfig file. Nothing is installed on the system and the owner's Chrome is never used.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

export const CACHE = process.env.LUCID_VISUAL_CACHE ?? join(homedir(), ".cache", "lucid-visual-compare");

const CHROME_VERSION = "159.0.8154.112";
const DOWNLOADS = {
  chrome: {
    url: `https://storage.googleapis.com/chrome-for-testing-public/${CHROME_VERSION}/linux64/chrome-headless-shell-linux64.zip`,
    sha256: "698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802",
  },
  inter: {
    url: "https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip",
    sha256: "9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e",
  },
} as const;
/** Libraries a headless server lacks; unpacked beside the browser from the distribution's own packages. */
const ARCH_LIBS = ["at-spi2-core", "libxcomposite", "libxdamage", "libxrandr", "libxkbcommon", "libxfixes", "libxrender", "libxi", "libxext", "fontconfig"];

async function fetchPinned(name: keyof typeof DOWNLOADS): Promise<string> {
  const { url, sha256 } = DOWNLOADS[name];
  const file = join(CACHE, `${name}.zip`);
  if (!existsSync(file)) {
    const res = await fetch(url);
    if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
    writeFileSync(file, new Uint8Array(await res.arrayBuffer()));
  }
  const got = createHash("sha256").update(readFileSync(file)).digest("hex");
  if (got !== sha256) {
    rmSync(file);
    throw new Error(`${file}: sha256 ${got}, expected ${sha256}; deleted, run again`);
  }
  return file;
}

function eguiFonts(repo: string): string {
  const meta = JSON.parse(execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], { cwd: join(repo, "native"), maxBuffer: 1 << 28 }).toString());
  const pkg = meta.packages.find((p: { name: string }) => p.name === "epaint_default_fonts");
  if (!pkg) throw new Error("epaint_default_fonts is not in native/Cargo.lock");
  return join(pkg.manifest_path, "..", "fonts");
}

/** Prepares the cache and returns the path of the wrapper that starts the browser with the private fonts. */
export async function setup(repo: string): Promise<string> {
  mkdirSync(CACHE, { recursive: true });
  const wrapper = join(CACHE, "chromium");
  const shell = join(CACHE, "browsers", "chrome-headless-shell-linux64", "chrome-headless-shell");
  if (!existsSync(shell)) {
    mkdirSync(join(CACHE, "browsers"), { recursive: true });
    execFileSync("bsdtar", ["-xf", await fetchPinned("chrome"), "-C", join(CACHE, "browsers")]);
  }

  const fonts = join(CACHE, "fonts");
  if (!existsSync(join(fonts, "Hack-Regular.ttf"))) {
    mkdirSync(join(CACHE, "inter"), { recursive: true });
    mkdirSync(fonts, { recursive: true });
    execFileSync("bsdtar", ["-xf", await fetchPinned("inter"), "-C", join(CACHE, "inter"), "extras/ttf"]);
    const ttf = join(CACHE, "inter", "extras", "ttf");
    for (const f of readdirSync(ttf)) if (/^Inter-.*\.ttf$/.test(f)) copyFileSync(join(ttf, f), join(fonts, f));
    const egui = eguiFonts(repo);
    for (const f of ["NotoEmoji-Regular.ttf", "Hack-Regular.ttf"]) copyFileSync(join(egui, f), join(fonts, f));
  }

  const libs = join(CACHE, "libs", "usr", "lib");
  const missing = () => spawnSync("ldd", [shell], { env: { ...process.env, LD_LIBRARY_PATH: libs } }).stdout.toString().includes("not found");
  if (missing()) {
    mkdirSync(join(CACHE, "pkgs"), { recursive: true });
    mkdirSync(join(CACHE, "libs"), { recursive: true });
    for (const name of ARCH_LIBS) {
      const url = execFileSync("pacman", ["-Sp", name]).toString().trim().split("\n").at(-1)!;
      const pkg = join(CACHE, "pkgs", `${name}.pkg.tar.zst`);
      if (url.startsWith("file://")) copyFileSync(url.slice(7), pkg);
      else writeFileSync(pkg, new Uint8Array(await (await fetch(url)).arrayBuffer()));
      execFileSync("bsdtar", ["-xf", pkg, "-C", join(CACHE, "libs"), "usr/lib"]);
    }
    if (missing()) throw new Error(`${shell}: libraries still missing (ldd)`);
  }

  const alias = (from: string, to: string) => `<alias binding="same"><family>${from}</family><prefer><family>${to}</family><family>Noto Emoji</family></prefer></alias>`;
  const conf = join(CACHE, "fonts.conf");
  writeFileSync(conf, `<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <dir>${fonts}</dir>
  <cachedir>${join(CACHE, "fccache")}</cachedir>
  ${["sans-serif", "serif", "system-ui", "ui-sans-serif"].map((f) => alias(f, "Inter")).join("\n  ")}
  ${alias("monospace", "Hack")}
</fontconfig>
`);
  writeFileSync(wrapper, `#!/bin/sh\nexport FONTCONFIG_FILE='${conf}' LD_LIBRARY_PATH='${libs}'\nexec '${shell}' "$@"\n`);
  chmodSync(wrapper, 0o755);
  return wrapper;
}
