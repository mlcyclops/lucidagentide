// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/git_sweep.ts - P-OWN.1: the commit gate's pure half.
//
// PR #395 happened because `git add -A` does not care who wrote a file. When several sessions share
// a checkout, a sweeping stage/commit/stash from one agent silently carries the others' uncommitted
// edits along. The gate refuses exactly those commands (`git add -A|--all|.|-u|--update`,
// `git commit -a|--all|-am`, bare `git stash`/`stash push`/`stash save` without a pathspec) while the
// tree holds dirty files owned by SOMEONE ELSE, names the owner, and tells the agent to stage the
// explicit paths it owns.
//
// Two pure functions, no I/O: `gitSweeps` parses a bash command line the way the agent's bash tool
// receives it (compound commands, quotes, `git -C dir`, global `-c k=v` options) and lists the
// sweeping git calls it contains (redirections, comments, here-documents and line continuations are read
// as bash reads them); `sweepDecision` combines that with the ownership picture from
// checkout_owners.ts. The parse is deliberately conservative and well-defined rather than a full
// shell: this gate is a coordination guard between cooperating sessions, not a trust boundary (the
// security gate stays authoritative), so a missed exotic spelling costs a collision, not a breach.

import type { Owner } from "./checkout_owners.ts";

export type SweepKind = "add-all" | "add-update" | "commit-all" | "stash-all";
/** `dir`: the `-C <dir>` the call named (the last one wins, as in git), so the gate resolves the checkout
 *  the sweep lands in rather than the caller's cwd. Relative to the cwd when relative. Absent otherwise. */
export type GitSweep = { kind: SweepKind; text: string; dir?: string; paths?: string[] };
// `paths`: the literal pathspecs an `add -A|-u` named (relative to `dir` or the cwd). Present only when
// every pathspec is a plain path: the sweep then stages only under those paths, and the gate weighs only
// the dirty files there. Absent means the whole tree.

// Inside double quotes bash only honors a backslash before these; elsewhere `\P` stays two chars,
// which is what keeps a quoted Windows path like "C:\Program Files\Git\bin\git.exe" intact.
const DQ_ESCAPABLE: Record<string, true> = { $: true, "`": true, '"': true, "\\": true, "\n": true };

/** A here-document whose body starts after the current line. `literal`: a quoted delimiter, nothing in the body runs. */
interface Heredoc { delim: string; tabs: boolean; literal: boolean }

/** The word after `<<`: `-`, then a delimiter that is quoted or starts like a name (`1<<2` is arithmetic). */
const HEREDOC_WORD = /(-?)[ \t]*(?:'([^'\n]*)'|"([^"\n]*)"|(\\?)([A-Za-z_][\w.-]*))/y;
/** A shell named on the line that opens a here-document: the body is then commands. */
const SHELL_ON_LINE = /(^|[\s|;&(/])(bash|sh|zsh|dash|ksh)($|[\s<>|;&)])/;
/** How many delimiters that never come are searched for before here-documents are no longer looked for. */
const HEREDOC_MISS_MAX = 16;

/** Where the body starting at `from` ends: the offset of its delimiter line and of what follows; null when that
 *  line never comes. */
function heredocEnd(command: string, from: number, h: Heredoc): { body: number; next: number } | null {
  const line = new RegExp(`^${h.tabs ? "\\t*" : ""}${h.delim.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`, "gm");
  line.lastIndex = from;
  const m = line.exec(command);
  return m ? { body: m.index, next: m.index + m[0].length + 1 } : null;
}

/** Split a bash command line into simple-command segments on unquoted `&&`, `||`, `|`, `;`, `&`,
 *  newlines, parentheses and backticks. Quotes and backslash escapes are honored so a `;` inside a
 *  commit message does not split, and so are the `&` and `|` of a redirection (`2>&1`, `>|`). Comments
 *  are dropped, and so is a here-document's body unless a shell reads it: it is data, and a quote in
 *  either would hide the commands that follow. */
function splitSegments(command: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: "'" | '"' | null = null;
  let depth = 0; // open `$(` in the current double quote, whose commands may open a here-document
  let heredocs: Heredoc[] = [];
  let misses = 0;
  let lineStart = 0;
  for (let i = 0; i < command.length; i++) {
    const ch = command[i]!;
    if (ch === "\\" && command[i + 1] === "\n" && quote !== "'") { i++; continue; }
    if (ch === "<" && command[i + 1] === "<" && (!quote || (quote === '"' && depth > 0))) {
      HEREDOC_WORD.lastIndex = i + 2;
      const m = command[i + 2] === "<" ? null : HEREDOC_WORD.exec(command);
      const end = m ? HEREDOC_WORD.lastIndex : command[i + 2] === "<" ? i + 3 : i + 2;
      if (m) heredocs.push({ delim: m[2] ?? m[3] ?? m[5]!, tabs: m[1] === "-", literal: m[5] === undefined || m[4] === "\\" });
      cur += command.slice(i, end);
      i = end - 1;
      continue;
    }
    if (ch === "\n" && heredocs.length) {
      const shell = SHELL_ON_LINE.test(command.slice(lineStart, i));
      let next = i + 1;
      for (const h of shell || misses >= HEREDOC_MISS_MAX ? [] : heredocs) {
        const end = heredocEnd(command, next, h);
        if (!end) { misses++; break; }
        // bash runs the substitutions in the body of an unquoted delimiter.
        if (!h.literal) for (const [sub] of command.slice(next, end.body).matchAll(/\$\([^()]*\)|`[^`]*`/g)) out.push(...splitSegments(sub.slice(sub[0] === "$" ? 2 : 1, -1)));
        next = end.next;
      }
      heredocs = [];
      lineStart = next;
      if (quote) cur += ch;
      else { out.push(cur); cur = ""; }
      i = next - 1;
      continue;
    }
    if (quote) {
      cur += ch;
      if (ch === "\\" && quote === '"' && i + 1 < command.length && DQ_ESCAPABLE[command[i + 1]!]) { cur += command[++i]; continue; }
      if (ch === "(" && (depth > 0 || command[i - 1] === "$")) depth++;
      else if (ch === ")" && depth > 0) depth--;
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === "\\" && i + 1 < command.length) { cur += ch + command[++i]; continue; }
    if (ch === "'" || ch === '"') { quote = ch; depth = 0; cur += ch; continue; }
    // `#` starts a comment only where a word could start.
    if (ch === "#" && (i === 0 || (/[ \t\r\n;&|(<>]/.test(command[i - 1]!) && command[i - 2] !== "\\"))) {
      const end = command.indexOf("\n", i);
      i = (end < 0 ? command.length : end) - 1;
      continue;
    }
    const redirect = (ch === "&" && (command[i + 1] === ">" || command[i - 1] === ">" || command[i - 1] === "<")) || (ch === "|" && command[i - 1] === ">");
    if (!redirect && (ch === "&" || ch === "|" || ch === ";" || ch === "\n" || ch === "(" || ch === ")" || ch === "`")) {
      out.push(cur);
      cur = "";
      if (ch === "\n") lineStart = i + 1;
      if ((ch === "&" || ch === "|") && command[i + 1] === ch) i++;
      continue;
    }
    cur += ch;
  }
  out.push(cur);
  return out.map((s) => s.trim()).filter((s) => s.length > 0);
}

/** Whitespace tokenizer that strips quotes and resolves backslash escapes. A redirection, its descriptor and
 *  its target are no words of the command. */
function tokenize(segment: string): string[] {
  const out: string[] = [];
  let cur = "";
  let has = false;
  let target = false; // the next word is a redirection's target
  let quote: "'" | '"' | null = null;
  const end = (): void => {
    if (!has) return;
    if (!target) out.push(cur);
    target = false;
    cur = "";
    has = false;
  };
  for (let i = 0; i < segment.length; i++) {
    const ch = segment[i]!;
    if (quote) {
      if (ch === quote) { quote = null; continue; }
      if (ch === "\\" && quote === '"' && i + 1 < segment.length && DQ_ESCAPABLE[segment[i + 1]!]) { cur += segment[++i]; continue; }
      cur += ch;
      continue;
    }
    if (ch === "\\" && i + 1 < segment.length) { cur += segment[++i]; has = true; continue; }
    if (ch === "'" || ch === '"') { quote = ch; has = true; continue; }
    if (ch === " " || ch === "\t" || ch === "\r") { end(); continue; }
    if (ch === "<" || ch === ">" || (ch === "&" && segment[i + 1] === ">")) {
      if (/^\d+$/.test(cur)) { cur = ""; has = false; } // `2>`: the descriptor
      end();
      while ("<>&|".includes(segment[i + 1] ?? " ")) i++;
      if (segment[i] === "<" && segment[i - 1] === "<" && segment[i + 1] === "-") i++; // `<<- WORD`
      target = true;
      continue;
    }
    cur += ch;
    has = true;
  }
  end();
  return out;
}

const GIT_GLOBAL_WITH_VALUE: Record<string, true> = {
  "-C": true, "-c": true, "--git-dir": true, "--work-tree": true, "--namespace": true, "--super-prefix": true, "--config-env": true,
};

const STASH_NON_SWEEP: Record<string, true> = {
  list: true, show: true, pop: true, apply: true, drop: true, clear: true, branch: true, create: true, store: true,
};

function isGitProgram(tok: string): boolean {
  const base = tok.slice(Math.max(tok.lastIndexOf("/"), tok.lastIndexOf("\\")) + 1).toLowerCase();
  return base === "git" || base === "git.exe";
}

/** Words that run the next one as the program. The value is how their options behave: "env" understands env's own
 *  flags (`-S STRING` is not followed), "flags" skips `-x` style options that take no value (`command -p`, `nohup`,
 *  `time -p`) and covers the shell's words in front of a command, "timeout" also skips its duration. */
const WRAPPERS: Record<string, "env" | "flags" | "nice" | "sudo" | "timeout"> = {
  env: "env", command: "flags", builtin: "flags", exec: "flags", nohup: "flags", time: "flags", nice: "nice", sudo: "sudo", timeout: "timeout",
  "!": "flags", "{": "flags", if: "flags", then: "flags", else: "flags", elif: "flags", while: "flags", until: "flags", do: "flags",
};
/** The options of each that take the next word as their value. */
const WITH_VALUE: Record<"env" | "flags" | "nice" | "sudo" | "timeout", readonly string[]> = {
  env: ["-u", "--unset", "-C", "--chdir"],
  flags: [],
  nice: ["-n"],
  sudo: ["-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-U", "-R", "-T", "--user", "--group"],
  timeout: ["-k", "-s", "--kill-after", "--signal"],
};

/** Skip what precedes the program word: `NAME=value` assignments and the wrapper commands above, in any
 *  order and depth (`env A=1 command git ...`). Returns the index of the program word, or -1 when the
 *  segment is a lookup rather than a run (`command -v git`) or uses a form this parser does not follow
 *  (`env -S "git add -A"`): those are reported as unknown so the caller can decide. */
function programIndex(tokens: string[]): number | "unknown" {
  let i = 0;
  while (i < tokens.length) {
    const t = tokens[i]!;
    if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(t)) { i++; continue; }
    const mode = WRAPPERS[t];
    if (!mode) return i;
    i++;
    while (i < tokens.length && tokens[i]!.startsWith("-") && tokens[i] !== "-") {
      const o = tokens[i]!;
      if (o === "--") { i++; break; }
      if (mode === "flags" && (o === "-v" || o === "-V")) return -1; // `command -v git`: a lookup, runs nothing
      if (mode === "env" && (o === "-S" || o.startsWith("--split-string") || (o.startsWith("-") && !o.startsWith("--") && o.includes("S")))) return "unknown";
      i += WITH_VALUE[mode].includes(o) ? 2 : 1;
    }
    if (mode === "timeout") i++; // the duration
  }
  return -1;
}

/** The script a `bash -c` style call runs, or null. Options after the script's file name are the script's own. */
function shellScript(tokens: string[]): string | null {
  const at = programIndex(tokens);
  if (at === "unknown" || at < 0 || !/(^|[/\\])(bash|sh|zsh|dash|ksh)(\.exe)?$/.test(tokens[at] ?? "")) return null;
  for (let i = at + 1; i < tokens.length && /^[-+]/.test(tokens[i]!); i++) {
    if (/^-[A-Za-z]*c$/.test(tokens[i]!)) return tokens[i + 1] ?? null;
    if (/^[-+][oO]$/.test(tokens[i]!)) i++; // `-o pipefail`
  }
  return null;
}

/** Locate the git subcommand in a token list: skip assignments and wrapper commands, require a git
 *  program token, then skip global options. Returns the subcommand and its arguments, or null. A git
 *  run behind a wrapper form this parser does not follow is returned as `sub: "?"`, which the caller
 *  treats as a sweep: an unclassifiable git call must not slip past the gate. */
function gitInvocation(tokens: string[]): { sub: string; args: string[]; dir?: string } | null {
  const at = programIndex(tokens);
  if (at === "unknown") return tokens.some((t) => /(^|[\s/\\])git(\.exe)?(\s|$)/i.test(t)) ? { sub: "?", args: [] } : null;
  let i = at;
  if (i < 0 || i >= tokens.length || !isGitProgram(tokens[i]!)) return null;
  i++;
  let dir: string | undefined;
  while (i < tokens.length) {
    const t = tokens[i]!;
    if (!t.startsWith("-")) break;
    if (t === "-C") dir = tokens[i + 1];
    else if (t.startsWith("-C") && t.length > 2) dir = t.slice(2); // `-Cdir`
    i += GIT_GLOBAL_WITH_VALUE[t] ? 2 : 1;
  }
  if (i >= tokens.length) return null;
  return { sub: tokens[i]!, args: tokens.slice(i + 1), ...(dir ? { dir } : {}) };
}

/** A pathspec that names the whole tree, or one whose reach a plain path check cannot bound (git's
 *  magic `:(...)` forms and globs). */
function wideSpec(a: string): boolean {
  return a === "." || a === "./" || a === ":/" || a === ":/." || a.startsWith(":") || /[*?[]/.test(a);
}

/** `git add`: a sweep when it stages everything under its pathspecs without naming files (`-A`, `-u`,
 *  their long forms, or a whole-tree pathspec). With plain paths only, the sweep is scoped to them, so
 *  `git add -u -- src/mine.ts` is weighed against src/mine.ts alone. */
function classifyAdd(args: string[]): { kind: SweepKind; paths?: string[] } | null {
  let kind: SweepKind | null = null;
  let afterDashDash = false;
  let wide = false;
  const paths: string[] = [];
  for (const a of args) {
    if (!afterDashDash && a === "--") { afterDashDash = true; continue; }
    if (!afterDashDash && a.startsWith("-")) {
      if (a === "--all" || a === "--no-ignore-removal") kind = "add-all";
      else if (a === "--update") kind = kind ?? "add-update";
      else if (/^-[A-Za-z]+$/.test(a)) {
        if (a.includes("A")) kind = "add-all";
        else if (a.includes("u")) kind = kind ?? "add-update";
      }
      continue;
    }
    if (wideSpec(a)) wide = true;
    else paths.push(a);
  }
  if (wide) return { kind: kind ?? "add-all" };
  if (!kind) return null;
  return paths.length ? { kind, paths } : { kind };
}

function classifyCommit(args: string[]): SweepKind | null {
  for (const a of args) {
    if (a === "--") break;
    if (a === "--all") return "commit-all";
    if (/^-[A-Za-z]+$/.test(a) && a.includes("a")) return "commit-all";
  }
  return null;
}

function classifyStash(args: string[]): SweepKind | null {
  let i = 0;
  const first = args[0];
  if (first !== undefined && !first.startsWith("-")) {
    if (STASH_NON_SWEEP[first]) return null;
    if (first === "save") return "stash-all";
    if (first !== "push") return null;
    i = 1;
  }
  // Implicit or explicit `push`: any pathspec narrows the stash to those paths.
  for (; i < args.length; i++) {
    const a = args[i]!;
    if (a === "--") return i + 1 < args.length ? null : "stash-all";
    if (a === "-m" || a === "--message") { i++; continue; }
    if (a.startsWith("-")) continue;
    return null;
  }
  return "stash-all";
}

/** Every sweeping git call in `command`, in order, with the segment text it came from. */
export function gitSweeps(command: string): GitSweep[] {
  const out: GitSweep[] = [];
  for (const segment of splitSegments(command)) {
    const tokens = tokenize(segment);
    const script = shellScript(tokens);
    if (script !== null) { out.push(...gitSweeps(script)); continue; }
    const inv = gitInvocation(tokens);
    if (!inv) continue;
    const add = inv.sub === "add" ? classifyAdd(inv.args) : null;
    const kind = add?.kind ?? (inv.sub === "commit" ? classifyCommit(inv.args) : inv.sub === "stash" ? classifyStash(inv.args) : inv.sub === "?" ? "add-all" : null);
    if (kind) out.push({ kind, text: segment, ...(inv.dir ? { dir: inv.dir } : {}), ...(add?.paths ? { paths: add.paths } : {}) });
  }
  return out;
}

/** A refusal names git and the subcommand, never the command line (it can carry a message or a token). */
const SWEEP_NAME: Record<SweepKind, string> = { "add-all": "git add -A", "add-update": "git add -u", "commit-all": "git commit -a", "stash-all": "git stash" };

export type DirtyFile = { path: string; owner: Owner | null };

const OWNER_FILES_CAP = 8;
const UNOWNED_CAP = 8;
const MINE_CAP = 12;

function fileList(paths: string[], cap: number): string {
  const shown = paths.slice(0, cap).join(", ");
  return paths.length > cap ? `${shown} (+${paths.length - cap} more)` : shown;
}

/** Block iff `sweeps` is non-empty AND some dirty file belongs to a session other than `me`. The
 *  reason names each foreign owner with its files, warns about unowned dirty files, and ends with
 *  the explicit `git add` the agent should run instead. */
export function sweepDecision(input: { sweeps: GitSweep[]; me: Owner; dirty: DirtyFile[] }): { block: boolean; reason?: string } {
  if (input.sweeps.length === 0) return { block: false };
  const foreign = new Map<string, { owner: Owner; files: string[] }>();
  const unowned: string[] = [];
  const mine: string[] = [];
  for (const d of input.dirty) {
    if (!d.owner) { unowned.push(d.path); continue; }
    if (d.owner.id === input.me.id) { mine.push(d.path); continue; }
    let f = foreign.get(d.owner.id);
    if (!f) { f = { owner: d.owner, files: [] }; foreign.set(d.owner.id, f); }
    f.files.push(d.path);
  }
  if (foreign.size === 0) return { block: false };
  const owners = [...foreign.values()].sort((a, b) => (a.owner.name < b.owner.name ? -1 : a.owner.name > b.owner.name ? 1 : 0));
  const first = input.sweeps[0]!;
  const lines = [`Refused: \`${SWEEP_NAME[first.kind]}\` would sweep uncommitted edits owned by another session in this checkout.`];
  for (const o of owners) lines.push(`- "${o.owner.name}" (${o.owner.id}): ${fileList(o.files.sort(), OWNER_FILES_CAP)}`);
  if (unowned.length > 0) lines.push(`Warning: unowned dirty files (no session on record; likely the operator): ${fileList(unowned.sort(), UNOWNED_CAP)}`);
  const suggestion = mine.length > 0
    ? `git add ${mine.sort().slice(0, MINE_CAP).map((p) => (/\s/.test(p) ? `"${p}"` : p)).join(" ")}`
    : "you have no recorded edits in this checkout";
  lines.push(`Stage explicit paths you own instead: ${suggestion}`);
  return { block: true, reason: lines.join("\n") };
}
