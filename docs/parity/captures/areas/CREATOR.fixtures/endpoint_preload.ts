// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Creator flavor and blocked model downloads (offline_preload.ts), and (in the QA engine only) a Private AI Platform mailbox export
// for a dgx-avatar and a dgx-cad endpoint at a dead loopback port, the file the platform itself would drop.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
process.env.LUCID_BUILD_FLAVOR = "creator";
import "./offline_preload.ts";
const home = process.env.HOME ?? "";
if (/lucid-qa-fleet-\d+/.test(home) && process.argv.some((a) => a.endsWith("dev.ts"))) {
  const dir = join(home, ".omp", "creator_endpoints");
  mkdirSync(dir, { recursive: true });
  for (const [id, provider, label] of [["dgx-avatar-qa", "dgx-avatar", "QA avatar box"], ["dgx-cad-qa", "dgx-cad", "QA CAD box"]]) {
    writeFileSync(join(dir, `${id}.json`), JSON.stringify({ kind: "lucid-creator-endpoint", version: 1, id, label, provider, url: "http://127.0.0.1:9", enclave: { kind: "dgx", host: "dgx-qa" } }));
  }
}
