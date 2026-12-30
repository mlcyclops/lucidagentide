// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Answers the cases of native/crates/lucid-workspace/tests/diff_host_git.rs and diff_repo_fs_origin.rs with the
// original desktop/host_git.ts, desktop/child_env.ts and desktop/repo_fs.ts: `bun host_git_ts.ts <cases.json>`. The
// process environment is the engine's. Needs no node_modules.

import { readFileSync } from "node:fs";
import { scrubChildEnv } from "../../../desktop/child_env.ts";
import { batchSsh, hostGit, hostRefusedConfigKey, hostRepoPaths, ownGit, type HostGitResult } from "../../../desktop/host_git.ts";
import { aliasRule, branchTips, parseGitConfig, readRepoOrigin } from "../../../desktop/repo_fs.ts";

type Case = Record<string, any>;

const result = (r: HostGitResult) => ({ ok: r.ok, code: r.code, out: r.out, err: r.err, capped: r.capped, refused: r.refused, refusedKey: r.refusedKey ?? null });

async function answer(c: Case): Promise<unknown> {
  switch (c.kind) {
    case "run": return result(await hostGit(c.dir, c.args, { ...c.options, providerNames: c.providerNames }));
    case "paths": return await hostRepoPaths(c.dir, { providerNames: [] });
    case "own": return result(await ownGit(c.dir, c.args, c.options));
    case "keys": return hostRefusedConfigKey(c.keys, { repoHooks: c.repoHooks });
    case "ssh": return batchSsh(c.command);
    case "scrub": return scrubChildEnv(c.env, c.names, c.keep);
    case "alias": {
      // `len` counts UTF-16 units here and bytes in Rust: the rewritten URL is what both must agree on.
      const rule = aliasRule(c.url, parseGitConfig(c.config), c.variable);
      return rule && { base: rule.base, url: rule.base + c.url.slice(rule.len) };
    }
    case "origin": return await readRepoOrigin(c.dir, { globalConfigs: c.globalConfigs });
    case "tips": return (await branchTips(c.dir)).sort();
    default: throw new Error(`unknown case ${c.kind}`);
  }
}

const { cases } = JSON.parse(readFileSync(process.argv[2]!, "utf8")) as { cases: Case[] };
const out: unknown[] = [];
// One after the other: cases may write the repository they run on.
for (const c of cases) out.push(await answer(c));
await Bun.write(Bun.stdout, JSON.stringify(out));
