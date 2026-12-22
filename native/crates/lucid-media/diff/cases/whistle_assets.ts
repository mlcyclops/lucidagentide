// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whistle_assets: calls the original TS functions. `exists` is encoded as the list of
// present paths; `bytes` as its length (only the length is read).
import { WHISTLE_ASSETS, resolveWhistleDir, verifyWhistleAsset, type WhistleAssetSpec } from "../../../../../desktop/whistle_assets.ts";

export default function cases(): Record<string, unknown[]> {
  const all = (d: string) => WHISTLE_ASSETS.map((a) => `${d}/${a.name}`);
  type R = { env: Record<string, string>; resourcesPath?: string; stagedDir?: string; present: string[] };
  const rs: R[] = [
    { env: {}, present: [] },
    { env: {}, present: all("/x") },
    { env: { LUCID_WHISTLE_DIR: "/env" }, resourcesPath: "/res", stagedDir: "/staged", present: [...all("/env"), ...all("/res/whistle"), ...all("/staged")] },
    { env: {}, resourcesPath: "/res", stagedDir: "/staged", present: [...all("/res/whistle"), ...all("/staged")] },
    { env: {}, stagedDir: "/staged", present: all("/staged") },
    { env: { LUCID_WHISTLE_DIR: "/env" }, stagedDir: "/staged", present: ["/env/needle.js", "/env/needle.wasm", ...all("/staged")] },
    { env: { LUCID_WHISTLE_DIR: "" }, resourcesPath: "/res", stagedDir: "/staged", present: ["/res/whistle/whistle.cact"] },
    { env: { LUCID_WHISTLE_DIR: "/e/" }, resourcesPath: "/r/", present: [...all("/e"), ...all("/r/whistle")] },
    { env: {}, resourcesPath: "/r/", present: all("/r/whistle") },
    { env: {}, resourcesPath: "a/./b/..", present: all("a/whistle") },
    { env: { LUCID_WHISTLE_DIR: "/日本" }, present: all("/日本") },
    { env: { OTHER: "/env" }, resourcesPath: "", stagedDir: "", present: all("/env") },
  ];
  const resolve = rs.map((r) => {
    const set = new Set(r.present);
    return { in: r, out: resolveWhistleDir({ env: r.env, resourcesPath: r.resourcesPath, stagedDir: r.stagedDir, exists: (p) => set.has(p) }) };
  });
  const spec: WhistleAssetSpec = { name: "needle.js", url: "https://x/needle.js", sha256: "ab".repeat(32), bytes: 4 };
  const vs: [WhistleAssetSpec, number, string][] = [
    [spec, 4, spec.sha256], [spec, 4, spec.sha256.toUpperCase()], [spec, 3, spec.sha256], [spec, 5, "zz"], [spec, 4, "cd".repeat(32)],
    [spec, 4, "ABC"], [spec, 4, ""], [spec, 0, ""], [WHISTLE_ASSETS[2], 16919407, WHISTLE_ASSETS[2].sha256], [WHISTLE_ASSETS[1], 1, "x"],
    [spec, 4, "é".repeat(13)], [spec, 4, "a".repeat(10) + "😀bc"], [spec, 4, "😀".repeat(7)],
  ];
  return {
    resolveWhistleDir: resolve,
    verifyWhistleAsset: vs.map(([s, len, h]) => ({ in: { spec: s, len, sha256: h }, out: verifyWhistleAsset(s, new Uint8Array(len), h) })),
  };
}
