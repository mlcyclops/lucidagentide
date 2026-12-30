// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/brief_differential.rs: builds inputs (this repo's PROGRESS.md and DECISIONS.md, and
// seeded generated logs, records and git output), runs harness/brief/ on them and prints inputs and outputs as JSON.
// Deterministic: the same checkout gives the same text. Run: bun native/fixtures/lucid-features/brief_cases.ts

import { readFileSync } from "node:fs";
import { join } from "node:path";

import { prng, type Prng } from "../../crates/lucid-features/diff/prng.ts";
import { buildChangeGraph, buildSchemaChanges, parseGitChanges, renderAnnexes } from "../../../harness/brief/change_graph.ts";
import { renderCkl, renderPoamCsv } from "../../../harness/brief/compliance.ts";
import {
  buildEngineeringUpdate, buildPodcastScript, mergeUpdates, parseAdrs, parseProgress, renderEngineeringBrief,
  renderScript, ScriptOnlyBackend, speakable, type AarLike, type ActivityLine, type BriefRole, type EngineeringUpdate,
} from "../../../harness/brief/engineering_update.ts";

const ROOT = join(import.meta.dir, "..", "..", "..");
const ROLES: (BriefRole | undefined)[] = [undefined, "developer", "security", "manager", "executive"];
const PERIODS = [7, 14, 30] as const;

// Pieces the parsers, the scrubbers, the keyword lists and the speech rules look for, and what can break them.
const WORDS = [
  "gate", "Gate", "vault", "VAULT", "egress", "audit log", "key.store", "keystore", "api key", "at\u00a0rest",
  "blast\u{1f600}radius", "blast radius", "fail-closed", "contain", "containment", "allow list", "air-gap", "CUI",
  "\u212Aey", "\u017Fecret", "se\u017F\u017Fion", "secret", "token", "session", "scanner", "Fix", "fixed", "regressed",
  "bro\u212Ae", "harden", "patch", "codeql", "ADR-0066", "adr-12", "ADR-0066's", "P-EXEC.2", "P-GOAL", "p-exec.3",
  "CCI-002450", "SC-28", "TASK-017", "#123", "v1.8.26", "3.13.11", "2.0", "POA&M", "poa&m", "AAR", "TTS", "STT", "KG",
  "&", "+", "%", "/", "|", "\u00b7", "\u2022", "\u2192", "\u279c", "->", "(", ")", "[", "]", "()", "( , )", "( - )",
  "`edit.mode`", "`", "```", "**bold**", "**", "*", "_it_", "~", "# ", "## ", "###### ", "####### ", ":", ";", ",",
  ".", "!", "?", "...", "-", "--", "\u2013", "\u2014", "<b>", "\"quoted\"", "\\", "\t", "\u00a0", "\u0085", "\ufeff",
  "\u2028", "\r\n", "\n", "\r", "\u{1f389}", "\u{10428}", "\u00df", "\u00e9t\u00e9", "\u0149", "resolved", "closed", "vulnerability", "in process",
  "prompt injection", "trust label", "login", "oauth", "race", "flaw", "classified", "offline", "whitelist", "the",
  "work", "of", "engine", "page", "report", "DEPENDS ON", "depends on", "Blocked by", "blocked BY", "**Status:**",
] as const;
const GLUE = [" ", " ", " ", "", "  "] as const;

function phrase(r: Prng, max: number): string {
  return r.many(WORDS, max).map((w) => w + r.pick(GLUE)).join("");
}
function line(r: Prng, max: number): string {
  return phrase(r, max).replace(/[\n\r\u2028\u2029]/g, " ");
}

const EOL = ["\n", "\n", "\n", "\n\n", "\r\n", "\n  \n", "\u2028"] as const;

function progressMd(r: Prng): string {
  const out: string[] = [];
  const entries = r.below(14);
  if (r.below(2)) out.push("# PROGRESS.md", "", line(r, 6));
  for (let i = 0; i < entries; i++) {
    const day = `2026-${r.pick(["10", "11", "12"])}-${String(1 + r.below(28)).padStart(2, "0")}`;
    if (r.below(3) === 0) out.push(r.pick(["---", "---", "  ---  ", "-----", "--- x"]), r.pick([`**${line(r, 5)}**`, line(r, 4)]));
    else out.push(r.pick(["## ", "## ", "##\t", "##", "### "]) + line(r, 6));
    for (const name of ["shipped", "stubbed", "next"]) {
      if (r.below(4) === 0) continue;
      const note = r.pick(["", "", ` (${day})`, ` (${day}, v1.2.3)`, " (no date)", `(${day})`]);
      const label = r.pick([name, name, name, name.toUpperCase()]);
      out.push(`${r.pick(["- ", "- ", "  - ", "* ", ""])}**${label}${name === "shipped" ? note : ""}:** ${phrase(r, r.pick([8, 8, 60]))}`);
      if (r.below(5) === 0) out.push(phrase(r, 5));
    }
    if (r.below(3) === 0) out.push("");
  }
  return out.join(r.pick(EOL));
}

function decisionsMd(r: Prng): string {
  const out: string[] = [];
  const entries = r.below(10);
  for (let i = 0; i < entries; i++) {
    const id = `ADR-${String(r.below(900)).padStart(r.pick([1, 4]), "0")}`;
    const tail = r.pick([
      "", "", ` (2026-11-${10 + r.below(19)}, ${r.pick(["Accepted", "Proposed", "Deferred", "finding", "scope/plan", "Accepted - BUILT", "(design)"])})`,
      " (2026-11-01)", " (no date, Proposed)",
    ]);
    out.push(`${r.pick(["## ", "## ", "##  ", "### "])}${id} ${r.pick(["-", "--", "\u2013", "\u2014", ""])} ${line(r, r.pick([6, 6, 40]))}${tail}`);
    if (r.below(2)) out.push(`**Status:** ${r.pick(["Accepted - BUILT.", "Proposed - SCOPE/PLAN.", "Proposed - FINDING, decision DEFERRED.", "Accepted.", "built", "", line(r, 8)])}`);
    out.push(phrase(r, 30));
    if (r.below(2)) out.push(`${r.pick(["DEPENDS ON", "Blocked by", "depends on"])} ${line(r, 3)}${r.pick([id, "#42", "adr-7"])}.`);
  }
  return out.join(r.pick(EOL));
}

function aar(r: Prng): AarLike | null {
  if (r.below(2)) return null;
  const out: AarLike = {};
  if (r.below(2)) out.outcome = r.pick(["met", "stopped", "max-iterations", "", line(r, 3)]);
  if (r.below(2)) out.outcomeReason = phrase(r, 40);
  if (r.below(2)) out.iterations = r.below(9);
  if (r.below(2)) out.toolCalls = { shell: r.below(9), edit: r.below(9) };
  if (r.below(2)) out.loc = r.below(3) === 0 ? null : { added: r.below(9999), removed: r.below(99) };
  if (r.below(2)) out.errors = Array.from({ length: r.below(4) }, (_, iter) => ({ iter, detail: phrase(r, 30) }));
  if (r.below(2)) out.blocks = Array.from({ length: r.below(4) }, () => (r.below(2) ? { reason: phrase(r, 30) } : {}));
  return out;
}

function activity(r: Prng): ActivityLine[] | null {
  if (r.below(3) === 0) return null;
  const count = () => r.pick([0, 0, 1, 2, 42, 999, 1000, 1234567]);
  return Array.from({ length: r.below(4) }, (): ActivityLine => ({
    repo: r.pick(["LUCID", "a-repo", "x | y", line(r, 3)]),
    commits: count(), branches: r.pick([0, 1, 3]), prsMerged: count(), prsOpen: count(), prsKnown: r.below(2) === 1,
    added: count(), removed: count(), files: count(),
    ...(r.below(5) === 0 ? { notRead: r.pick(["", "no git", line(r, 8)]) } : {}),
    ...(r.below(5) === 0 ? { gap: r.pick(["", "the log", line(r, 8)]) } : {}),
  }));
}

/** Every text one update renders to. */
interface Rendered { update: EngineeringUpdate; briefs: string[]; scripts: string[]; csv: string; ckl: string }

function rendered(u: EngineeringUpdate): Rendered {
  return {
    update: u,
    briefs: ROLES.map((role) => renderEngineeringBrief(u, role)),
    scripts: ROLES.map((role) => renderScript(buildPodcastScript(u, role))),
    csv: renderPoamCsv(u, u.label),
    ckl: renderCkl(u, u.label),
  };
}

interface Input {
  doc: number; label: string; sinceDate: string | null; recentWindow: number | null; periodDays: number | null;
  activity: ActivityLine[] | null; aar: AarLike | null;
}

interface Case { in: Input; out: Rendered }

function run(docs: { progress: string; decisions: string }[], i: Input): Case {
  const d = docs[i.doc]!;
  const built = buildEngineeringUpdate({
    label: i.label, progressMd: d.progress, decisionsMd: d.decisions, aar: i.aar,
    ...(i.recentWindow === null ? {} : { recentWindow: i.recentWindow }),
    ...(i.sinceDate === null ? {} : { sinceDate: i.sinceDate }),
  });
  const u = { ...built, ...(i.periodDays === null ? {} : { periodDays: i.periodDays }), ...(i.activity === null ? {} : { activity: i.activity }) };
  return { in: i, out: rendered(u) };
}

const r = prng(0x5eed);
const docs = [{ progress: readFileSync(join(ROOT, "PROGRESS.md"), "utf8"), decisions: readFileSync(join(ROOT, "DECISIONS.md"), "utf8") }];
const cases: Case[] = [];

// This repository's logs: the three report periods, counted back from the newest dated entry.
const newest = parseProgress(docs[0]!.progress).map((e) => e.date ?? "").sort().at(-1) ?? "2026-12-01";
for (const days of PERIODS) {
  const since = new Date(Date.parse(newest) - days * 86_400_000).toISOString().slice(0, 10);
  cases.push(run(docs, {
    doc: 0, label: "lucidagentide", sinceDate: since, recentWindow: null, periodDays: days, aar: null,
    activity: [{ repo: "lucidagentide", commits: 1234, branches: 8, prsMerged: 56, prsOpen: 7, prsKnown: true, added: 123456, removed: 7890, files: 1001 }],
  }));
}
cases.push(run(docs, { doc: 0, label: "lucidagentide", sinceDate: null, recentWindow: 40, periodDays: null, activity: null, aar: null }));

for (let n = 0; n < 400; n++) {
  docs.push({ progress: progressMd(r), decisions: decisionsMd(r) });
  cases.push(run(docs, {
    doc: n + 1,
    label: r.pick(["Repo", "a, b", "x & <y> \"z\"", "", line(r, 4)]),
    sinceDate: r.pick([null, null, "", "2026-11-01", "2026-12-20", "2027-01-01"]),
    recentWindow: r.pick([null, null, 0, 1, 3, 50]),
    periodDays: r.pick([null, ...PERIODS, 1, 1000]),
    activity: activity(r),
    aar: aar(r),
  }));
}

const parsed = docs.map((d) => ({ progress: parseProgress(d.progress), adrs: parseAdrs(d.decisions) }));

const merges = Array.from({ length: 20 }, () => {
  const parts = Array.from({ length: r.below(4) }, () => ({ repo: r.pick(["a", "b", ""]), doc: 1 + r.below(400) }));
  const u = mergeUpdates(parts.map((p) => ({ repo: p.repo, u: buildEngineeringUpdate({ label: p.repo, progressMd: docs[p.doc]!.progress, decisionsMd: docs[p.doc]!.decisions }) })));
  return { in: parts, out: u };
});

const speech = Array.from({ length: 1500 }, () => {
  const text = r.many(WORDS, 25).map((w) => w + r.pick([...GLUE, "\n"])).join("");
  return { in: text, out: speakable(text) };
});

const PATHS = [
  "desktop/renderer/app.ts", "desktop/dev.ts", "desktop/settings_store.ts", "harness/brief/compliance.ts",
  "harness/contracts.ts", "harness/personal/store.ts", "harness/personal.ts", "scanner-sidecar/scan.py",
  "tools/memory_data.ts", "extensions/vscode/x.ts", "README.md", "native/x.rs", "a/Migration_01.sql", "x/kg_store.rs",
  "desktop/sessions.ts", "desktop/report_store.ts", "desktop/cred_vault.ts", "old => desktop/new.ts",
  "harness/{a => b}/cred_vault.ts", "with space/session_1.ts", "quo\"ted.ts", "\u00e9.ts",
] as const;
const git = Array.from({ length: 200 }, () => {
  const count = () => r.pick(["0", "1", "7", "120", "-"]);
  const numstat = r.many(PATHS, 9).map((p) => `${count()}\t${count()}\t${p}`).join(r.pick(["\n", "\r\n"]));
  const nameStatus = r.many(PATHS, 9)
    .map((p) => `${r.pick(["A", "M", "D", "R100", "T"])}\t${r.below(4) === 0 ? `gone.ts\t${p}` : p}`).join("\n");
  const range = r.pick(["the last 7 days", "main..HEAD"]);
  const notRead = r.pick([null, null, null, "", "Not read: no git"]);
  const out = {
    files: [...parseGitChanges(numstat, nameStatus)],
    annexes: renderAnnexes(buildChangeGraph(numstat, nameStatus, range), buildSchemaChanges(numstat, nameStatus), notRead ?? undefined),
  };
  return { in: { numstat, nameStatus, range, notRead }, out };
});

const script = buildPodcastScript(cases[0]!.out.update, "developer");
const scriptOnly = { in: script, out: await new ScriptOnlyBackend().synthesize(script) };

// A string cut inside a surrogate pair goes out as UTF-8, where the lone half is U+FFFD.
await Bun.write(Bun.stdout, JSON.stringify({ docs, parsed, cases, merges, speech, git, scriptOnly }, (_, v) => (typeof v === "string" ? v.toWellFormed() : v)));
