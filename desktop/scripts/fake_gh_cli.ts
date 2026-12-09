// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fake_gh_cli.ts - P-ISSUE.1 (ADR-0784): the GitHub CLI the Issues demo puts on the QA engine's
// PATH. It answers the five commands the Issues panel runs from the fixture JSON beside it (the same files the
// unit tests parse), honoring --state and --assignee @me like gh does, and refuses anything else. Never used by
// the product at runtime. Launched through the shim fake_gh.ts builds, so it runs on every OS.

import { readFileSync } from "node:fs";
import { join } from "node:path";

const FIX = join(import.meta.dir, "fixtures", "issue_gh");
const ME = "octo-me";
const args = process.argv.slice(2);
const flag = (name: string): string | undefined => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined; };
const fixture = (name: string): unknown => JSON.parse(readFileSync(join(FIX, name), "utf8"));

function list(kind: "issue" | "pr"): void {
  const state = flag("--state") ?? "open";
  const mine = flag("--assignee") === "@me";
  const rows = fixture(kind === "pr" ? "pr_list.json" : "issue_list.json");
  const keep = (Array.isArray(rows) ? rows : []).filter((r: { state?: string; assignees?: { login?: string }[] }) => {
    const s = String(r.state ?? "OPEN").toUpperCase();
    const stateOk = state === "all" || (state === "open" ? s === "OPEN" : s !== "OPEN");
    return stateOk && (!mine || (r.assignees ?? []).some((a) => a.login === ME));
  });
  process.stdout.write(JSON.stringify(keep));
}

const [cmd, sub] = args;
if (cmd === "--version") console.log("gh version 2.99.0 (fake, LUCID QA)");
else if (cmd === "auth" && sub === "status") console.error(`github.com\n  Logged in to github.com account ${ME} (fake)`);
else if ((cmd === "issue" || cmd === "pr") && sub === "list") list(cmd);
else if ((cmd === "issue" || cmd === "pr") && sub === "view") {
  const name = `${cmd}_view_${args[2] ?? ""}.json`;
  try { process.stdout.write(readFileSync(join(FIX, name), "utf8")); }
  catch { console.error(`GraphQL: Could not resolve to an issue or pull request with the number of ${args[2]}.`); process.exit(1); }
} else {
  console.error(`fake gh: unsupported command: ${args.join(" ")}`);
  process.exit(1);
}
