// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { cockpitLaunchPlan, safeLaunchPath } from "./cockpit_launch.ts";

const yes = () => true;

test("safeLaunchPath accepts an absolute existing path of plain characters", () => {
  expect(safeLaunchPath("/Applications/LUCID.app/Contents/Resources/bin/lucid", yes)).toBe("/Applications/LUCID.app/Contents/Resources/bin/lucid");
  expect(safeLaunchPath("C:\\Program Files\\LUCID\\bin\\lucid.exe", yes)).toBe("C:\\Program Files\\LUCID\\bin\\lucid.exe");
});

test("safeLaunchPath rejects relative, missing, and shell-active env paths", () => {
  expect(safeLaunchPath("bin/lucid", yes)).toBeNull();
  expect(safeLaunchPath("", yes)).toBeNull();
  expect(safeLaunchPath("/opt/lucid", () => false)).toBeNull();
  for (const bad of ['/x"; rm -rf ~; "', "/x$(id)", "/x`id`", "/x;id", "/x&calc", "/x|sh", "/x\nid", "/x%PATH%"]) expect(safeLaunchPath(bad, yes)).toBeNull();
});

test("cockpitLaunchPlan keeps env-derived paths off the command line on every platform", () => {
  const argv = ["/opt/lucid app/bun", "/opt/lucid app/harness/launcher/lucid_acp.ts"];
  for (const platform of ["win32", "darwin", "linux"]) {
    const plan = cockpitLaunchPlan(platform, argv, true)!;
    expect(plan.args.join(" ")).not.toContain("/opt/lucid");
    expect(plan.env).toEqual({ LUCID_COCKPIT_ARG0: argv[0]!, LUCID_COCKPIT_ARG1: argv[1]! });
  }
  expect(cockpitLaunchPlan("linux", ["/a/lucid"], true)!.args).toEqual(["-e", "sh", "-c", '"$LUCID_COCKPIT_ARG0" cockpit']);
  expect(cockpitLaunchPlan("linux", ["/a/lucid"], false)).toBeNull();
  expect(cockpitLaunchPlan("win32", ["C:\\a\\lucid.exe"], true)!.args.at(-1)).toBe('"\"%LUCID_COCKPIT_ARG0%\" cockpit"');
  expect(cockpitLaunchPlan("darwin", ["/a/lucid"], true)!.args[1]).toBe('tell application "Terminal" to do script (quoted form of (system attribute "LUCID_COCKPIT_ARG0") & " cockpit")');
});
