// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Answers the cases of native/crates/lucid-workspace/tests/diff_report_copy.rs with the original desktop/report_copy.ts:
// `bun report_copy_ts.ts <cases.json>`. The process environment is the engine's. Needs no node_modules.

import { plugin } from "bun";
import { readFileSync } from "node:fs";

// desktop/settings_store.ts (personalBaseDir) also names one constant of a package, which no report copy reads. The
// modules are imported after this, not statically: a static import would be resolved before the stand-in is there.
plugin({ name: "no-packages", setup: (b) => { b.module("@oh-my-pi/pi-wire", () => ({ exports: { DEFAULT_RELAY_URL: "" }, loader: "object" })); } });
const { cleanCopies, copyName, emptyRepo, fetchCopy, pruneCopies, removeOldCopies, userSettings, withCopy } = await import("../../../desktop/report_copy.ts");
const { aliasRule, readRepoOrigin } = await import("../../../desktop/repo_fs.ts");

type Case = Record<string, any>;

async function answer(c: Case): Promise<unknown> {
  switch (c.kind) {
    case "name": return copyName(c.repo, c.sha256);
    case "settings": return await userSettings(c.repo, 8_000);
    case "fetch": {
      const origin = (await readRepoOrigin(c.repo))!;
      const user = (await userSettings(c.repo, 8_000))!;
      const rule = aliasRule(origin.rawUrl, user, "insteadof");
      const address = rule ? rule.base + origin.rawUrl.slice(rule.len) : origin.rawUrl;
      const r = await withCopy(copyName(c.repo, origin.sha256), (dir) => fetchCopy(dir, origin, address, user, c.tips, 25_000));
      return { ok: r.ok, err: r.err };
    }
    case "prune": pruneCopies(new Set(c.keep)); return null;
    case "clean": cleanCopies(c.busyMs); return null;
    case "removeOld": await removeOldCopies(); return null;
    case "empty": emptyRepo(); return null;
    default: throw new Error(`unknown case ${c.kind}`);
  }
}

const { cases } = JSON.parse(readFileSync(process.argv[2]!, "utf8")) as { cases: Case[] };
const out: unknown[] = [];
// One after the other: cases write the copies the next one reads.
for (const c of cases) out.push(await answer(c));
await Bun.write(Bun.stdout, JSON.stringify(out));
process.exit(0);
