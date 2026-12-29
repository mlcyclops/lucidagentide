// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/ux_pr_gate.ts: the UX review gate for pull requests (P-SETUX.1, ADR-0617, AGENTS.md invariant #12).
//
//   bun run tools/ux_pr_gate.ts --base <ref> --head <ref> --body-file <path>
//   bun run tools/ux_pr_gate.ts                      # base origin/master, head HEAD, body from $PR_BODY
//   bun run tools/ux_pr_gate.ts --stack <pr>         # that PR and every open PR below it in its stack, each with its
//                                                    # own body and its own diff ($GH_TOKEN, branches fetched)
//
// When the PR changes any UI surface (desktop/renderer/** except tests, bundles and vendor; desktop/*.html;
// mockups/**; the Rust app's UI sources, see isRustUiPath), the PR body must carry the "## UX review" section
// from .github/pull_request_template.md with EVERY checklist box ticked, or one explicit line `UX: N/A (reason)`.
// On a Rust UI change a reason that only names where the change is (placeOnlyReason) does not count.
// Independently, every ADDED line of a UI file is scanned for U+2014 (em dash, forbidden by AGENTS.md
// "Writing style"); hits fail with file:line.
// The decision is the pure `evaluateUxGate`; only the CLI below touches git. Checklist: docs/UX-PR-CHECKLIST.md.
//
// P-PROMPTBARS.1 (ADR-0753, invariant #13): a PR that changes prompt-bar code (a file every bar shares, or an added
// line in a bar's own module that uses the shared attach and send helpers or the bar's own controls, or a Rust
// file of one bar's prompt box, per tools/prompt_bars.json) must carry one `Prompt bars:` line that
// names every bar in that registry, or says `all`,
// so a fix made on one bar is checked against the others. This applies whether or not the UI checklist does.

import { readFileSync } from "node:fs";
import { join } from "node:path";

/** The checklist items, in template order. A box matches an item when its text starts with `key`. */
export const UX_CHECKLIST: readonly { key: string; text: string }[] = [
  { key: "Complexity budget", text: "a new control, card, rail button or overlay removes, merges or justifies one; new count stated" },
  { key: "Discoverability", text: "every button that opens a surface lands on the relevant section, in front of the current view" },
  { key: "Z-order", text: "any new overlay declares its layer in the documented stack (docs/UX-REVIEW.md)" },
  { key: "Text layout", text: "invariant #11: one-line ellipsized labels, minmax(220px,1fr) or wider, no prose in a flex row" },
  { key: "No em dashes", text: "no U+2014 in any added string, comment or doc" },
  { key: "Honest states", text: "empty, loading and error states say what is true; no wall of zeros, no fake success" },
  { key: "Keyboard and focus", text: "Esc closes, focus moves in and returns, every icon button has an accessible name" },
  { key: "Light and dark themes", text: "checked in both themes" },
  { key: "New-user path", text: "a first-run user can reach and understand the change without reading docs" },
  { key: "Served bytes", text: "build-renderer, then a marker grepped in the served /app.js or /styles.css; screenshot or recording attached (Rust app: before and after screenshots of the built app)" },
  { key: "Real-UI check", text: "the changed control driven with real input in every layout it lives in; elementFromPoint proves it is on top; kept as desktop/scripts/demo_<id>.mjs (Rust app: an egui_kittest test in native/crates/<crate>/tests/)" },
  { key: "Spacing", text: "auditBoxes (desktop/scripts/demo_p_spacing_1.mjs) passes on the changed surface in every layout: no touching boxes, stacked fields share a width, even card rhythm (Rust app: audit_harness)" },
];

const EM_DASH = "\u2014";

/** Normalize a repo-relative path (Windows separators, leading ./). */
function norm(path: string): string {
  return path.trim().replace(/\\/g, "/").replace(/^\.\//, "");
}

/** The crates that draw the Rust app's window (lucid-webview places web pages over it), and the kit's fonts. */
const RUST_UI = /^native\/crates\/(?:lucid-(?:app|ui|ui-kit|webview)\/src|lucid-ui-kit\/fonts)\//;
const RUST_TEST = /\/tests\/|[/_]tests\.rs$/;

/** True when `path` is a UI source of the Rust app: not its tests or its notes. */
export function isRustUiPath(path: string): boolean {
  const p = norm(path);
  return RUST_UI.test(p) && !p.endsWith(".md") && !RUST_TEST.test(p);
}

/** True when `path` is a UI surface: desktop/renderer/** (not *.test.ts, *.bundle.js, vendor/), desktop/*.html, mockups/**,
 *  or a UI source of the Rust app (isRustUiPath). */
export function isUiPath(path: string): boolean {
  const p = norm(path);
  if (isRustUiPath(p)) return true;
  if (p.startsWith("desktop/renderer/")) {
    if (p.endsWith(".test.ts")) return false;
    if (p.endsWith(".bundle.js")) return false;
    if (p.startsWith("desktop/renderer/vendor/")) return false;
    return true;
  }
  if (/^desktop\/[^/]+\.html$/.test(p)) return true;
  return p.startsWith("mockups/");
}

/** Drop HTML comments so template hints (and boxes inside them) never count as answers. */
export function stripHtmlComments(text: string): string {
  return text.replace(/<!--[\s\S]*?(?:-->|$)/g, "");
}

/** The reason from a `UX: N/A (reason)` line, or null. Placeholder reasons ("reason", "why") do not count. */
export function naReason(body: string): string | null {
  for (const line of stripHtmlComments(body).split(/\r?\n/)) {
    const m = /^\s*(?:[-*]\s+)?\**UX:\**\s*N\/A\s*\((.*)\)\s*$/i.exec(line);
    if (!m) continue;
    const reason = (m[1] ?? "").trim();
    if (reason.length < 3 || /^(reason|why)$/i.test(reason)) continue;
    return reason;
  }
  return null;
}

/** True when an N/A reason only says WHERE the change is ("Rust only, no desktop/renderer change") and not that
 *  nothing visible changes. */
export function placeOnlyReason(reason: string): boolean {
  return /\b(rust|native|egui|electron|renderer|mockups?)\b|desktop\//i.test(reason)
    && !/\b(no|nothing) visible\b|\bidentical\b|\bcomments?\b/i.test(reason);
}

/** The lines of the "UX review" section (heading level 2 or 3), up to the next heading of the same or higher level. */
export function uxSection(body: string): string[] | null {
  const lines = stripHtmlComments(body).split(/\r?\n/);
  const start = lines.findIndex((l) => /^#{2,3}\s+UX review\b/i.test(l.trim()));
  if (start < 0) return null;
  const level = /^#+/.exec(lines[start]!.trim())![0].length;
  const out: string[] = [];
  for (const line of lines.slice(start + 1)) {
    const h = /^(#{1,6})\s/.exec(line.trim());
    if (h && h[1]!.length <= level) break;
    out.push(line);
  }
  return out;
}

export interface Checkbox { checked: boolean; text: string }

/** Markdown task-list items (`- [ ] x`, `* [x] x`). */
export function checkboxes(lines: readonly string[]): Checkbox[] {
  const out: Checkbox[] = [];
  for (const line of lines) {
    const m = /^\s*[-*]\s+\[([ xX])\]\s+(.*)$/.exec(line);
    if (m) out.push({ checked: m[1] !== " ", text: (m[2] ?? "").trim() });
  }
  return out;
}

export interface AddedLine { file: string; line: number; text: string }

/** Every added line of a unified diff (`git diff --unified=0` or wider), with its new-file line number. */
export function parseAddedLines(diff: string): AddedLine[] {
  const out: AddedLine[] = [];
  let file: string | null = null;
  let inHunk = false;
  let next = 0;
  for (const raw of diff.split("\n")) {
    const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
    if (line.startsWith("diff --git ")) { file = null; inHunk = false; continue; }
    if (!inHunk) {
      if (line.startsWith("+++ ")) {
        const target = line.slice(4).replace(/\t$/, ""); // git appends a tab after names containing spaces
        file = target === "/dev/null" ? null : norm(target.replace(/^b\//, ""));
      }
    }
    const hunk = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) { inHunk = true; next = Number(hunk[1]); continue; }
    if (!inHunk || file === null) continue;
    if (line.startsWith("+")) { out.push({ file, line: next, text: line.slice(1) }); next++; }
    else if (line.startsWith(" ")) next++;
  }
  return out;
}

/** One prompt bar of tools/prompt_bars.json: `ui` holds its controls' selectors (input, plus, files, images); `rust`
 *  the files and directories (ending in /) that hold this bar in the Rust app. */
export interface PromptBar { id: string; name: string; module: string; goal: string; carries: string[]; ui: Record<string, string>; rust?: string[] }

/** tools/prompt_bars.json: the bars, the files every bar shares (ending in / for a directory), and the helper names
 *  that mark prompt-bar code. */
export interface PromptBarRegistry { bars: PromptBar[]; shared: string[]; markers: string[] }

export function loadPromptBars(): PromptBarRegistry {
  return JSON.parse(readFileSync(join(import.meta.dir, "prompt_bars.json"), "utf8")) as PromptBarRegistry;
}

/** A selector as it appears in source: `[data-x]` and `.cls` by their names, `#id` as written (a bare id is too common a word). */
function selectorToken(sel: string): string {
  const attr = /^\[([^\]=]+)\]$/.exec(sel);
  if (attr) return attr[1]!;
  return sel.startsWith(".") ? sel.slice(1) : sel;
}

/** Why this PR is prompt-bar work: each shared file it changes, and per bar the first changed Rust file of its own and
 *  the first added line in its module that uses a marker helper or one of its controls. Empty when it is not. */
export function promptBarTouches(reg: PromptBarRegistry, changedFiles: readonly string[], addedLines: readonly AddedLine[]): string[] {
  const changed = changedFiles.map(norm);
  // A registry entry is a file, or a directory (ending in /) that covers its non-test Rust sources.
  const under = (entry: string) => changed.filter((f) =>
    entry.endsWith("/") ? f.startsWith(entry) && f.endsWith(".rs") && !RUST_TEST.test(f) : f === entry);
  const out = reg.shared.flatMap(under).map((f) => `${f} (shared by every prompt bar)`);
  for (const bar of reg.bars) {
    const rust = bar.rust?.flatMap(under)[0];
    if (rust) out.push(`${rust} (${bar.name})`);
    const tokens = [...reg.markers, ...Object.values(bar.ui).map(selectorToken)];
    const hit = addedLines.find((a) => a.file === bar.module && tokens.some((t) => a.text.includes(t)));
    if (hit) out.push(`${hit.file}:${hit.line} (${bar.name})`);
  }
  return out;
}

/** The text after `Prompt bars:` on its line (comments dropped), or null when there is no such line with real text. */
export function promptBarsLine(body: string): string | null {
  for (const line of stripHtmlComments(body).split(/\r?\n/)) {
    const m = /^\s*(?:[-*]\s+)?\**Prompt bars:\**\s*(.*)$/i.exec(line);
    const text = m?.[1]?.trim() ?? "";
    if (text.length >= 3) return text;
  }
  return null;
}

export interface UxGateInput {
  changedFiles: readonly string[];
  prBody: string;
  addedLines: readonly AddedLine[];
  /** tools/prompt_bars.json; without it the prompt-bar check does not run. */
  promptBars?: PromptBarRegistry;
}

export interface UxGateResult {
  ok: boolean;
  uiFiles: string[];
  /** "skip": no UI file changed; "na": an explicit N/A line; "checklist": the section was evaluated. */
  mode: "skip" | "na" | "checklist";
  errors: string[];
  emDashes: AddedLine[];
  /** Why the prompt-bar check applied (promptBarTouches); empty when it did not. */
  promptBars: string[];
}

/** The whole decision. Pure: no git, no network, no filesystem. */
export function evaluateUxGate(input: UxGateInput): UxGateResult {
  const uiFiles = input.changedFiles.map(norm).filter((p) => p !== "" && isUiPath(p));
  const emDashes = input.addedLines.filter((a) => isUiPath(a.file) && a.text.includes(EM_DASH));
  const errors: string[] = [];
  let mode: UxGateResult["mode"] = "skip";

  if (uiFiles.length > 0) {
    const reason = naReason(input.prBody);
    // On a Rust UI change, "no desktop/renderer change" says where the change is, not that nobody sees it.
    const refused = reason !== null && uiFiles.some(isRustUiPath) && placeOnlyReason(reason) ? reason : null;
    if (reason !== null && refused === null) {
      mode = "na";
    } else {
      mode = "checklist";
      const section = uxSection(input.prBody);
      if (section === null) {
        errors.push(
          `This PR changes ${uiFiles.length} UI file(s) but the PR body has no "## UX review" section and no "UX: N/A (reason)" line that counts. ` +
            "Copy the section from .github/pull_request_template.md (checklist: docs/UX-PR-CHECKLIST.md).",
        );
      } else {
        const boxes = checkboxes(section);
        for (const item of UX_CHECKLIST) {
          const want = item.key.toLowerCase();
          const box = boxes.find((b) => b.text.replace(/^[*_`\s]+/, "").toLowerCase().startsWith(want));
          if (!box) errors.push(`UX review: the "${item.key}" checkbox is missing.`);
          else if (!box.checked) errors.push(`UX review: "${item.key}" is not checked.`);
        }
      }
      if (refused !== null && errors.length > 0) {
        errors.unshift(
          `"UX: N/A (${refused})" does not count: the reason "${refused}" names the place of the change, not what the user sees. ` +
            'Tick the "## UX review" checklist, or if nothing a user sees changes, say that, for example: UX: N/A (no visible change: refactor, same output).',
        );
      }
    }
  }

  const promptBars = input.promptBars ? promptBarTouches(input.promptBars, input.changedFiles, input.addedLines) : [];
  if (input.promptBars && promptBars.length > 0) {
    const ids = input.promptBars.bars.map((b) => b.id);
    const line = promptBarsLine(input.prBody);
    if (line === null) {
      errors.push(
        `This PR changes prompt-bar code (${promptBars.join("; ")}) but the PR body has no "Prompt bars:" line. ` +
          `Name every bar in tools/prompt_bars.json (${ids.join(", ")}) with what this PR did for it or why it is outside that bar's goal, or write "Prompt bars: all" when the change covers each one (AGENTS.md invariant #13).`,
      );
    } else if (!/^all\b/i.test(line)) {
      const named = new Set(line.toLowerCase().match(/[a-z0-9-]+/g) ?? []);
      const missing = ids.filter((id) => !named.has(id));
      if (missing.length) errors.push(`Prompt bars: the line does not name ${missing.join(", ")}. Say for each bar what this PR did for it or why it is outside that bar's goal (tools/prompt_bars.json).`);
    }
  }

  for (const hit of emDashes) {
    errors.push(`${hit.file}:${hit.line}: added line contains an em dash (U+2014); use a comma, colon, period or hyphen.`);
  }
  return { ok: errors.length === 0, uiFiles, mode, errors, emDashes, promptBars };
}

/** What the gate needs of a pull request, as the GitHub API returns it. */
export interface Pull { number: number; state: string; body: string | null; base: { ref: string }; head: { sha: string }; stack?: { number: number } | null }

/** PR `top` and every open PR below it in its stack, lowest first. One label on the top PR stands for the whole stack,
 *  and each PR answers for its own changes: the top one's "N/A" says nothing about a screen changed below it. */
export async function stackPulls(top: number, get: (path: string) => Promise<unknown>): Promise<Pull[]> {
  const pull = await get(`pulls/${top}`) as Pull;
  if (!pull.stack) return [pull];
  const stack = await get(`stacks/${pull.stack.number}`) as { pull_requests: { number: number; state: string }[] };
  const at = stack.pull_requests.findIndex((p) => p.number === top);
  if (at < 0) throw new Error(`stack ${pull.stack.number} does not list #${top}`);
  const below = stack.pull_requests.slice(0, at).filter((p) => p.state === "open");
  return [...await Promise.all(below.map((p) => get(`pulls/${p.number}`) as Promise<Pull>)), pull];
}

// ---------------------------------------------------------------- CLI (the only part that runs git or the network)

function git(args: string[]): string {
  const r = Bun.spawnSync(["git", "-c", "core.quotePath=false", ...args], { stdout: "pipe", stderr: "pipe" });
  if (r.exitCode !== 0) throw new Error(`git ${args.join(" ")} failed: ${r.stderr.toString().trim()}`);
  return r.stdout.toString();
}

function flag(args: readonly string[], name: string): string | undefined {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : undefined;
}

async function github(path: string): Promise<unknown> {
  const repo = process.env.GITHUB_REPOSITORY ?? "mlcyclops/lucidagentide";
  const r = await fetch(`https://api.github.com/repos/${repo}/${path}`, {
    headers: { accept: "application/vnd.github+json", ...(process.env.GH_TOKEN ? { authorization: `Bearer ${process.env.GH_TOKEN}` } : {}) },
  });
  if (!r.ok) throw new Error(`GitHub API ${path}: HTTP ${r.status}`);
  return r.json();
}

/** Runs the gate on `base...head` with `prBody`, prints the outcome under `name`, and says whether it passed. */
function check(name: string, base: string, head: string, prBody: string): boolean {
  const range = `${base}...${head}`;
  const changedFiles = git(["diff", "--name-only", "--no-renames", range]).split("\n").filter((l) => l.trim() !== "");
  const uiChanged = changedFiles.filter(isUiPath);
  const addedLines = uiChanged.length > 0
    ? parseAddedLines(git(["diff", "--unified=0", "--no-color", "--no-ext-diff", "--no-renames", range, "--", ...uiChanged]))
    : [];

  const result = evaluateUxGate({ changedFiles, prBody, addedLines, promptBars: loadPromptBars() });
  const gha = process.env.GITHUB_ACTIONS === "true";
  if (gha) for (const hit of result.emDashes) console.log(`::error file=${hit.file},line=${hit.line}::em dash (U+2014) in an added UI line`);

  if (result.mode === "skip") console.log(`${name}: no UI surface changed; checklist not required.`);
  else console.log(`${name}: ${result.uiFiles.length} UI file(s) changed; ${result.mode === "na" ? "UX: N/A declared" : "UX review checklist evaluated"}.`);
  if (result.promptBars.length) console.log(`${name}: prompt-bar code changed (${result.promptBars.join("; ")}); the "Prompt bars:" line was evaluated.`);
  if (result.ok) {
    console.log(`${name}: pass.`);
  } else {
    for (const e of result.errors) console.error(gha ? `::error::${name}: ${e}` : `x ${e}`);
    console.error(`${name}: FAIL (${result.errors.length} problem(s)). See docs/UX-PR-CHECKLIST.md.`);
  }
  return result.ok;
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  let ok = true;
  if (args.includes("--stack")) {
    const top = Number(flag(args, "--stack"));
    if (!Number.isInteger(top) || top <= 0) throw new Error("--stack needs a pull request number");
    for (const p of await stackPulls(top, github)) ok = check(`ux-pr-gate #${p.number}`, `origin/${p.base.ref}`, p.head.sha, p.body ?? "") && ok;
  } else {
    const bodyFile = flag(args, "--body-file");
    ok = check("ux-pr-gate", flag(args, "--base") ?? process.env.BASE_SHA ?? "origin/master", flag(args, "--head") ?? process.env.HEAD_SHA ?? "HEAD",
      bodyFile ? readFileSync(bodyFile, "utf8") : (process.env.PR_BODY ?? ""));
  }
  if (!ok) process.exit(1);
}
