// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { safeLaunchPath } from "./cockpit_launch.ts";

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
