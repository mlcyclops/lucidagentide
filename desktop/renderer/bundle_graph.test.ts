// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/bundle_graph.test.ts: the renderer bundle runs in a browser, so it holds no engine module.

import { expect, test } from "bun:test";
import { join } from "node:path";

test("the renderer bundle holds no engine module", async () => {
  const built = await Bun.build({ entrypoints: [join(import.meta.dir, "app.ts")], target: "browser" });
  expect(built.success).toBe(true);
  const text = await built.outputs[0]!.text();
  const modules = [...text.matchAll(/^\/\/ (\S+\.ts)$/gm)].map((m) => m[1]!);
  expect(modules.length).toBeGreaterThan(10);
  expect(modules.filter((m) => /(^|\/)(engine_vault|egress_policy|network_whitelist|kgw_url_fetch|fips_crypto)\.ts$/.test(m))).toEqual([]);
}, 60_000);
