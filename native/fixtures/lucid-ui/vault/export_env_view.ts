// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes env_view.json, the golden outputs of desktop/renderer/vault_env_view.ts's pure functions,
// checked by native/crates/lucid-ui/tests/vault_env_golden.rs.
//
// Run from anywhere: bun native/fixtures/lucid-ui/vault/export_env_view.ts
//
// Each case is one JSON object per line, non-ASCII escaped as \uXXXX. Markup becomes its visible text
// runs (every tag is a break, entities decoded, runs trimmed, empty ones dropped) plus the names of the
// ticked, disabled and "Replace my saved" boxes. All values are obvious fakes.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  importSummary, preselected, replacesGlobal, vaultEnvBodyHtml, vaultEnvScanHtml,
  type EnvImportResult, type EnvScan, type EnvScanRow,
} from "../../../../desktop/renderer/vault_env_view.ts";

const runs = (html: string): string[] =>
  html.replace(/<[^>]*>/g, "\n").split("\n")
    .map((s) => s.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&").trim())
    .filter(Boolean);
const unesc = (s: string): string => s.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
const boxes = (html: string, attr: string, flag?: string): string[] =>
  [...html.matchAll(new RegExp(`<input type="checkbox" ${attr}="([^"]*)"([^>]*)>`, "g"))]
    .filter((m) => !flag || m[2]!.includes(flag)).map((m) => unesc(m[1]!));

const row = (over: Partial<EnvScanRow>): EnvScanRow => ({
  name: "FAKE_STRIPE_KEY", line: 1, slot: "workspace", ref: "ws:0123456789abcdef:FAKE_STRIPE_KEY", envName: "FAKE_STRIPE_KEY",
  kind: "apikey", status: "new", last4: "0005", ...over,
});
const scan = (over: Partial<EnvScan> = {}): EnvScan => ({
  workspace: "/w/app", file: ".env", exists: true, problems: [], isGit: true, ignored: false, committed: false, tracked: false,
  rows: [
    row({}),
    row({ name: "GITHUB_TOKEN", line: 2, slot: "git-host", host: "github.com", ref: "git_pat_github_com", status: "same", last4: "001A" }),
    row({ name: "GH_TOKEN", line: 3, slot: "git-host", host: "github.com", ref: "git_pat_github_com", blocked: "same slot as GITHUB_TOKEN" }),
    row({ name: "<b>X&\"Y</b>", line: 4, last4: undefined, status: "replaces" }),
    row({ name: "OPENAI_API_KEY", line: 5, slot: "provider-key", ref: "key:openai", status: "replaces", last4: "FAKE" }),
    row({ name: "GITLAB_TOKEN", line: 6, slot: "git-host", host: "gitlab.com", ref: "git_pat_gitlab_com", status: "replaces", last4: undefined }),
    row({ name: "EMPTY_ONE", line: 7, blocked: "empty value", last4: undefined }),
    row({ name: "PATH", line: 8, blocked: "reserved name", status: "replaces" }),
    row({ name: "AZURE_DEVOPS_EXT_PAT", line: 9, slot: "git-host", ref: "git_pat_x", status: "new" }),
  ],
  ...over,
});
const repoRows: EnvScanRow[] = [
  row({ name: "OPENAI_API_KEY", slot: "workspace", fromRepo: true, status: "new" }),
  row({ name: "GITHUB_TOKEN", line: 2, slot: "workspace", fromRepo: true, status: "replaces", last4: undefined }),
  row({ name: "PLAIN", line: 3 }),
];

const scans: EnvScan[] = [
  scan({ exists: false, rows: [] }),
  scan({ exists: false, file: ".env.<local>", rows: [] }),
  scan({ rows: [] }),
  scan({ rows: [], problems: [{ line: 4, reason: "fake" }] }),
  scan({ rows: [], problems: [{ line: 2, reason: "a" }, { line: 9, reason: "b" }, { line: 11, reason: "c" }] }),
  scan(),
  scan({ committed: true, ignored: true }),
  scan({ committed: null, ignored: true, file: ".env.local" }),
  scan({ tracked: true, committed: true, rows: repoRows, problems: [{ line: 7, reason: "x" }] }),
  scan({ rows: [row({ last4: "" })] }),
];

const cases: unknown[] = [];
cases.push({ case: "body", runs: runs(vaultEnvBodyHtml()) });
for (const s of scans) {
  const h = vaultEnvScanHtml(s);
  cases.push({
    case: "scan", scan: s, runs: runs(h),
    checked: boxes(h, "data-venv-name", " checked"), disabled: boxes(h, "data-venv-name", " disabled"),
    confirm: boxes(h, "data-venv-confirm"), gitignoreBox: h.includes('data-venv-opt="gitignore"'),
    preselected: s.rows.filter(preselected).map((r) => r.name), replacesGlobal: s.rows.filter(replacesGlobal).map((r) => r.name),
  });
}

const imp = (over: Partial<EnvImportResult>): EnvImportResult => ({ imported: [], skipped: [], blanked: false, gitignored: false, committed: false, ...over });
const one = { name: "FAKE_A", ref: "ws:abc:FAKE_A", slot: "workspace" as const, envName: "FAKE_A" };
const two = { name: "FAKE_B", ref: "key:openai", slot: "provider-key" as const, envName: "OPENAI_API_KEY" };
const results: EnvImportResult[] = [
  imp({}),
  imp({ imported: [one] }),
  imp({ imported: [one, two], blanked: true, gitignored: true, committed: true }),
  imp({ skipped: [{ name: "GH_TOKEN", reason: "same slot as GITHUB_TOKEN" }, { name: "NOPE", reason: "not in the file" }] }),
  imp({ imported: [one], skipped: [{ name: "OPENAI_API_KEY", reason: "would replace your saved key; confirm the replacement to import it" }] }),
  imp({ imported: [one], fileProblem: ".env was not blanked and may still hold the values (fake)" }),
  imp({ fileProblem: ".env was not added to .gitignore (fake)", gitignored: false }),
  imp({ imported: [one, two], blanked: true, fileProblem: ".env was not added to .gitignore (fake)" }),
];
for (const r of results) cases.push({ case: "summary", result: r, ...importSummary(r) });

const ascii = (s: string): string => s.replace(/[^\x20-\x7e]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
writeFileSync(join(import.meta.dir, "env_view.json"), "[\n" + cases.map((c) => ascii(JSON.stringify(c))).join(",\n") + "\n]\n");
console.log(`wrote ${cases.length} cases`);
