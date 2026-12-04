// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Issue #735: the Windows build must not route the MXC executors through extraResources (electron-builder
// signs every .exe copied there), and its afterPack copy must keep Microsoft's bytes exactly.

import { afterEach, expect, test } from "bun:test";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";

const require = createRequire(import.meta.url);
const { withUnsignedMxc } = require("./mxc-unsigned.cjs") as {
  withUnsignedMxc: (build: Record<string, unknown>, source?: string) => {
    extraResources: { from: string }[];
    afterPack: (ctx: { appOutDir: string }) => Promise<void>;
  };
};
const winConfig = require("./electron-builder.win.cjs") as { extraResources: { from: string }[]; afterPack: unknown };

const dirs: string[] = [];
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }); });

test("the Windows config ships mxc outside the signed extraResources pass", () => {
  expect(winConfig.extraResources.some((r) => r.from === "mxc")).toBe(false);
  expect(winConfig.extraResources.some((r) => r.from === "runtimes")).toBe(true);
  expect(typeof winConfig.afterPack).toBe("function");
});

test("afterPack copies the executors byte for byte and skips .cache and .gitkeep", async () => {
  const src = mkdtempSync(join(tmpdir(), "mxc-src-"));
  const out = mkdtempSync(join(tmpdir(), "mxc-out-"));
  dirs.push(src, out);
  const exe = Buffer.from([0x4d, 0x5a, 0x90, 0x00, 0xff, 0x01]);
  mkdirSync(join(src, "win32-x64"));
  writeFileSync(join(src, "win32-x64", "wxc-exec.exe"), exe);
  mkdirSync(join(src, ".cache"));
  writeFileSync(join(src, ".cache", "tarball.tgz"), "x");
  writeFileSync(join(src, ".gitkeep"), "");

  const cfg = withUnsignedMxc({ extraResources: [{ from: "mxc" }, { from: "runtimes" }] }, src);
  expect(cfg.extraResources).toEqual([{ from: "runtimes" }]);
  await cfg.afterPack({ appOutDir: out });

  expect(readFileSync(join(out, "resources", "mxc", "win32-x64", "wxc-exec.exe")).equals(exe)).toBe(true);
  expect(existsSync(join(out, "resources", "mxc", ".cache"))).toBe(false);
  expect(existsSync(join(out, "resources", "mxc", ".gitkeep"))).toBe(false);
});
