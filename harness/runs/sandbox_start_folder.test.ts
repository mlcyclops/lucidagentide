// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_start_folder.test.ts - ADR-0858: a contained program starts in LUCID's start folder, which it
// can read and cannot write, on every sandbox backend.

import { describe, expect, test } from "bun:test";
import { appContainerArgs, BwrapBackend, seatbeltProfile, type SandboxCtx } from "./sandbox_exec.ts";
import { mxcRequest } from "./sandbox_mxc.ts";
import type { ProfileCaps } from "./profiles.ts";
import { parseHelperArgs } from "../../tools/appcontainer/lucid_appcontainer.ts";

const CAPS: ProfileCaps = { canWrite: true, canExec: true, canNetwork: false, isolation: "none" };
const ARGV = ["/opt/omp", "acp", "--cwd", "/work/ws"];
const SF = "/home/u/.config/LucidAgentIDE/omp-start";
const CTX = { workspace: "/work/ws", home: "/home/u", startFolder: SF } as SandboxCtx;

function at(args: readonly string[], ...seq: string[]): number {
  for (let i = 0; i + seq.length <= args.length; i++) if (seq.every((s, j) => args[i + j] === s)) return i;
  return -1;
}

describe("the start folder inside a sandbox (ADR-0858)", () => {
  test("bwrap mounts it read-only after the home and the workspace, and starts there", () => {
    const { args } = new BwrapBackend(() => true).wrap(ARGV, CAPS, CTX);
    const ro = at(args, "--ro-bind", SF, SF);
    expect(ro).toBeGreaterThan(-1);
    expect(ro).toBeGreaterThan(at(args, "--bind-try", "/home/u", "/home/u")); // the later mount wins
    expect(ro).toBeGreaterThan(at(args, "--bind", "/work/ws", "/work/ws"));
    expect(at(args, "--chdir", SF)).toBeGreaterThan(-1);
    expect(at(args, "--chdir", SF)).toBeLessThan(args.indexOf("--"));
  });

  test("seatbelt denies writing it", () => {
    expect(seatbeltProfile(CAPS, CTX)).toContain(`(deny file-write* (subpath ${JSON.stringify(SF)}))`);
  });

  test("the Windows helper is told the start folder and may only read it", () => {
    const w = { ...CTX, workspace: "C:\\work\\ws", startFolder: "C:\\Users\\u\\AppData\\Local\\LucidAgentIDE\\omp-start" } as SandboxCtx;
    const args = appContainerArgs(CAPS, w);
    expect(at(args, "--start-folder", w.startFolder!)).toBeGreaterThan(-1);
    expect(at(args, "--grant-rx", w.startFolder!)).toBeGreaterThan(-1);
    expect(at(args, "--grant-rw", w.startFolder!)).toBe(-1);
    const plan = parseHelperArgs([...args, "--deny-network", "--", "omp.exe", "acp"]) as { startFolder?: string; error?: string };
    expect(plan.error).toBeUndefined();
    expect(plan.startFolder).toBe(w.startFolder);
  });

  test("MXC starts the process there and lists it read-only, never read-write", () => {
    const w = { workspace: "C:\\work\\ws", startFolder: "C:\\Users\\u\\AppData\\Local\\LucidAgentIDE\\omp-start", grantRx: [], grantRw: [] } as SandboxCtx;
    const r = mxcRequest(CAPS, w, "appcontainer-dacl");
    expect(r.process.cwd).toBe(w.startFolder!);
    expect(r.filesystem.readonlyPaths).toContain(w.startFolder!);
    expect(r.filesystem.readwritePaths.map((p) => p.toLowerCase())).not.toContain(w.startFolder!.toLowerCase());
  });
});
