// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fake_gh_pr_cli.ts - P-GITPUSH.1 (ADR-0794): the GitHub CLI the Push and Create PR demo puts on the
// QA engine's PATH (through fake_gh.ts). Signed in; `repo view` names main as the default branch; a branch has no pull
// request until `pr create` runs, which records its arguments and the body file's text and prints the PR link, and
// from then on `pr view` answers that PR. State is one JSON file per working folder under QA_FAKE_GH_STATE, so the
// demo reads what gh was asked. Anything else is refused. Never used by the product at runtime.

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const args = process.argv.slice(2);
const dir = process.env.QA_FAKE_GH_STATE ?? "";
if (!dir) { console.error("fake gh: QA_FAKE_GH_STATE is not set"); process.exit(1); }
mkdirSync(dir, { recursive: true });
const key = createHash("sha256").update(process.cwd().toLowerCase().replace(/\\/g, "/")).digest("hex").slice(0, 16);
const file = join(dir, `${key}.json`);
type Created = { cwd: string; args: string[]; title: string; body: string; base: string; head: string; draft: boolean; url: string };
const state: { created: Created | null } = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : { created: null };
const flag = (name: string): string => args.find((a) => a.startsWith(`--${name}=`))?.slice(name.length + 3) ?? "";

const [cmd, sub] = args;
if (cmd === "--version") console.log("gh version 2.99.0 (fake, LUCID QA)");
else if (cmd === "auth" && sub === "status") console.error("github.com\n  Logged in to github.com account octo-me (fake)");
else if (cmd === "repo" && sub === "view") process.stdout.write(JSON.stringify({ defaultBranchRef: { name: "main" } }));
else if (cmd === "pr" && sub === "view") {
  const c = state.created;
  if (c) process.stdout.write(JSON.stringify({ number: 7, url: c.url, title: c.title, headRefName: c.head, state: "OPEN" }));
  else { console.error(`no pull requests found for branch "${process.cwd()}"`); process.exit(1); }
} else if (cmd === "pr" && sub === "create") {
  if (state.created) { console.error("a pull request for this branch already exists"); process.exit(1); }
  const bodyFile = flag("body-file");
  const created: Created = {
    cwd: process.cwd(), args, title: flag("title"), body: bodyFile ? readFileSync(bodyFile, "utf8") : "", base: flag("base"), head: flag("head"),
    draft: args.includes("--draft"), url: "https://github.com/acme/sample-platform/pull/7",
  };
  writeFileSync(file, JSON.stringify({ created }, null, 2));
  console.log(created.url);
} else {
  console.error(`fake gh: unsupported command: ${args.join(" ")}`);
  process.exit(1);
}
