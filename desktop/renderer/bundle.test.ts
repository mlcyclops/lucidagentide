// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The page is built for the browser by dev.ts at run time and by the packages: a module of the engine that reaches it
// (node:net has no browser version) stops both, and no typecheck sees it.

import { expect, test } from "bun:test";
import { join } from "node:path";

test("the page and its workers build for the browser", async () => {
  const entrypoints = ["app.ts", "design_worker.ts"].map((f) => join(import.meta.dir, f));
  const built = await Bun.build({ entrypoints, target: "browser", throw: false });
  expect(built.logs.filter((l) => l.level === "error").map((l) => l.message)).toEqual([]);
  expect(built.success).toBe(true);
}, 60_000);
