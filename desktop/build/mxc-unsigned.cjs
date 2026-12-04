// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/mxc-unsigned.cjs - issue #735: ship Microsoft's MXC executors with Microsoft's signature.
//
// mxc_runtime.ts pins every MXC file (wxc-exec.exe, wxc-host-prep.exe) by size and sha256 as published in
// Microsoft's npm tarball. electron-builder signs every .exe that `extraResources` copies
// (WinPackager.createTransformerForExtraFiles), so a signed release replaced Microsoft's Authenticode
// signature with ours, the bytes no longer matched the pin, and every signed Windows install ran with
// "mxc-refused" and no MXC isolation. The Windows build therefore drops the `mxc` extraResources entry and
// copies desktop/mxc into <resources>/mxc in afterPack instead: afterPack runs before signApp, and signApp
// only signs the top level of appOutDir plus resources/app.asar.unpacked and swiftshader, so the files
// reach the nsis, portable, msi and appx targets byte for byte.

const fs = require("node:fs");
const path = require("node:path");

const MXC_SOURCE = path.join(__dirname, "..", "mxc");

/** The package.json extraResources filter for `mxc`, applied by hand: skip `.cache/` and `.gitkeep`. */
function copyMxcTree(from, to) {
  let entries;
  try {
    entries = fs.readdirSync(from, { withFileTypes: true });
  } catch (e) {
    if (e && e.code === "ENOENT") return 0;
    throw e;
  }
  let copied = 0;
  for (const entry of entries) {
    if (entry.name === ".cache" || entry.name === ".gitkeep") continue;
    const src = path.join(from, entry.name);
    const dst = path.join(to, entry.name);
    if (entry.isDirectory()) {
      copied += copyMxcTree(src, dst);
    } else if (entry.isFile()) {
      fs.mkdirSync(to, { recursive: true });
      fs.copyFileSync(src, dst);
      copied += 1;
    }
  }
  return copied;
}

/** A copy of `build` whose mxc files bypass electron-builder's signing pass. */
function withUnsignedMxc(build, source = MXC_SOURCE) {
  const extraResources = (build.extraResources || []).filter((r) => r.from !== "mxc");
  if (build.afterPack) throw new Error("withUnsignedMxc: package.json build.afterPack is set; chain it here before adding a second hook");
  return {
    ...build,
    extraResources,
    afterPack: async (context) => {
      copyMxcTree(source, path.join(context.appOutDir, "resources", "mxc"));
    },
  };
}

module.exports = { copyMxcTree, withUnsignedMxc, MXC_SOURCE };
