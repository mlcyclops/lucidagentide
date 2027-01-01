// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden cases for the Rust fleet activate slice (native/crates/lucid-ui/src/areas/fleet/activate). Runs the TS pure
// functions and writes golden.json next to this file. Regenerate: bun native/fixtures/lucid-ui/fleet/activate/gen.ts

import { spinupLines, pickLine, walkTrack, clampName } from "../../../../../desktop/renderer/agent_spinup.ts";
import { folderKey, folderName } from "../../../../../desktop/renderer/agent_activate.ts";
import { foldProgressText } from "../../../../../desktop/renderer/agents_rail.ts";

const names = ["Ada", "Lucid Docs", "api-gateway", "A very long agent name that keeps on going", "  ", "\u00e9t\u00e9 \u{1F600} bot"];
const lines = names.map((n) => ({ name: n, clamped: clampName(n), lines: spinupLines(n) }));
const picks: [number, number, string][] = [];
const ada = spinupLines("Ada");
for (const el of [0, 29_999, 30_000, 90_000]) for (let i = 0; i < 40; i += 1) picks.push([i, el, pickLine(ada, i, el)]);
const tracks = [[700, 280, 25, 32], [60, 0, 25, 32], [100, 280, 25, 32], [400, 0, 25, 0], [300, 210, 36.7, 32]].map((a) => ({ args: a, out: walkTrack(a[0]!, a[1]!, a[2]!, a[3]!) }));
const keys = ["C:\\Code\\Api\\", "/home/a//", "/", "C:/", "  /x/y/  ", "c:\\"].map((p) => ({ p, key: folderKey(p), name: folderName(p) }));
const base = { from: "/a", to: "/b", mode: "copy" as const, files: 1234, bytes: 5_000_000, totalFiles: 98765, totalBytes: 3 * 1024 ** 3, cancellable: true };
const phases = (["waiting", "moving", "counting", "copying", "verifying", "saving", "repointing", "removing"] as const).map((phase) => ({ phase, text: foldProgressText({ ...base, phase }) }));
const small = foldProgressText({ ...base, phase: "copying", files: 3, totalFiles: 7, bytes: 10, totalBytes: 2048 });
await Bun.write(new URL("./golden.json", import.meta.url), JSON.stringify({ lines, picks, tracks, keys, phases, small }, null, 1) + "\n");
