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
// sweeping git calls it contains, reading it twice (as written, and again the way bash reads it) and keeping
// what either reading finds; `sweepDecision` combines that with the ownership picture from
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

/** Split a bash command line into simple-command segments on unquoted `&&`, `||`, `|`, `;`, `&`,
 *  newlines, parentheses and backticks. Quotes and backslash escapes are honored so a `;` inside a
 *  commit message does not split. */
function splitSegments(command: string): string[] {
  const out: string[] = [];
  let cur = "";
  let quote: "'" | '"' | null = null;
  for (let i = 0; i < command.length; i++) {
    const ch = command[i]!;
    if (quote) {
      cur += ch;
      if (ch === "\\" && quote === '"' && i + 1 < command.length && DQ_ESCAPABLE[command[i + 1]!]) { cur += command[++i]; continue; }
      if (ch === quote) quote = null;
      continue;
    }
    if (ch === "\\" && i + 1 < command.length) { cur += ch + command[++i]; continue; }
    if (ch === "'" || ch === '"') { quote = ch; cur += ch; continue; }
    if (ch === "&" || ch === "|" || ch === ";" || ch === "\n" || ch === "(" || ch === ")" || ch === "`") {
      out.push(cur);
      cur = "";
      if ((ch === "&" || ch === "|") && command[i + 1] === ch) i++;
      continue;
    }
    cur += ch;
  }
  out.push(cur);
  return out.map((s) => s.trim()).filter((s) => s.length > 0);
}

/** Whitespace tokenizer that strips quotes and resolves backslash escapes. */
function tokenize(segment: string): string[] {
  const out: string[] = [];
  let cur = "";
  let has = false;
  let quote: "'" | '"' | null = null;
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
    if (ch === " " || ch === "\t" || ch === "\r") {
      if (has) { out.push(cur); cur = ""; has = false; }
      continue;
    }
    cur += ch;
    has = true;
  }
  if (has) out.push(cur);
  return out;
}

/** A here-document whose body starts at the next line. `literal`: a quoted delimiter, nothing in the body runs. */
interface Heredoc { delim: string; tabs: boolean; literal: boolean }

/** What follows `<<`: `-` (tabs are stripped), then the delimiter word, quoting and all. */
const HEREDOC_WORD = /(-?)[ \t]*((?:'[^'\n]*'|"[^"\n]*"|\\.|[^\s;&|<>()'"\\])+)/y;
/** A shell named on the line that opens a here-document: the body is then commands. */
const SHELL_ON_LINE = /(^|[\s|;&(/])(bash|sh|zsh|dash|ksh)($|[\s<>|;&)])/;
/** How many delimiters that never come are searched for before here-documents are no longer looked for. */
const HEREDOC_MISS_MAX = 16;
/** The characters that end a word. */
const WORD_END = " \t\r\n;&|<>()";

/** Where the body starting at `from` ends: the offset of its delimiter line and of what follows; null when that
 *  line never comes. */
function heredocEnd(command: string, from: number, h: Heredoc): { body: number; next: number } | null {
  const line = new RegExp(`^${h.tabs ? "\\t*" : ""}${h.delim.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`, "gm");
  line.lastIndex = from;
  const m = line.exec(command);
  return m ? { body: m.index, next: m.index + m[0].length + 1 } : null;
}

/** `command` again as bash reads it: comments, here-document bodies and redirections left out, continued lines
 *  joined and `$'...'` decoded. A here-document a shell reads stays. What a substitution inside double quotes or an
 *  unquoted here-document runs follows as a script of its own. */
function shellReading(command: string): string[] {
  const substituted: string[] = [];
  let heredocs: Heredoc[] = [];
  let misses = 0;
  let lineStart = 0;
  let i = 0;

  /** A double-quoted string from its opening quote, each substitution in it read as code and replaced by `$`. */
  const quoted = (): string => {
    let text = command[i++]!;
    while (i < command.length) {
      const ch = command[i]!;
      if (ch === "\\") { if (command[i + 1] !== "\n") text += command.slice(i, i + 2); i += 2; continue; }
      if (ch === "`" || (ch === "$" && command[i + 1] === "(" && command[i + 2] !== "(")) { substitution(); text += "$"; continue; }
      text += ch;
      i++;
      if (ch === '"') break;
    }
    return text;
  };

  /** The `$(...)` or backtick substitution starting at `i`. */
  const substitution = (): void => {
    const close = command[i] === "`" ? "`" : ")";
    i += close === "`" ? 1 : 2;
    substituted.push(code(close));
  };

  /** Step over a redirection's target; what it substitutes still runs. */
  const target = (close?: string): void => {
    while (i < command.length && command[i] !== close) {
      const ch = command[i]!;
      if ((ch === "<" || ch === ">") && command[i + 1] === "(") substitution();
      else if (WORD_END.includes(ch)) break;
      else if (ch === "\\") i += 2;
      else if (ch === "'") { const end = command.indexOf("'", i + 1); i = end < 0 ? command.length : end + 1; }
      else if (ch === '"') quoted();
      else if (ch === "`" || (ch === "$" && command[i + 1] === "(")) substitution();
      else i++;
    }
  };

  /** Code from `i` to the end of the command, or to the `close` of the substitution it is in. */
  const code = (close?: ")" | "`"): string => {
    const out: string[] = [];
    let depth = 0;      // `(` opened here
    let braces = 0;     // open `${`: no comment and no redirection inside
    let word = 0;       // where the current word starts in `out`
    let start = true;   // a word could start here, so `#` opens a comment
    // `2>`, `{fd}<<`: the word in front of a redirection names its descriptor.
    const dropDescriptor = (): void => { if (/^(\d+|\{\w+\})$/.test(out.slice(word).join(""))) out.length = word; };
    while (i < command.length) {
      const ch = command[i]!;
      const next = command[i + 1];
      if (ch === close && depth === 0) { i++; break; }
      if (ch === "\\") {
        if (next !== "\n") { out.push(command.slice(i, i + 2)); start = false; }
        i += 2;
      } else if (ch === "'") {
        const end = command.indexOf("'", i + 1);
        const stop = end < 0 ? command.length : end + 1;
        out.push(command.slice(i, stop));
        i = stop;
        start = false;
      } else if (ch === "$" && next === "'") {
        let text = ""; // in `$'...'` a backslash takes the next character, a quote included
        for (i += 2; i < command.length && command[i] !== "'"; i++) {
          if (command[i] === "\\" && i + 1 < command.length) i++;
          text += command[i];
        }
        i++;
        out.push(`'${text.replaceAll("'", "'\\''")}'`);
        start = false;
      } else if (ch === '"') {
        out.push(quoted());
        start = false;
      } else if (ch === "#" && start && !braces) {
        // Inside backticks the closing one ends a comment too.
        while (i < command.length && command[i] !== "\n" && !(close === "`" && command[i] === "`")) i++;
      } else if (ch === "`" || ((ch === "<" || ch === ">" || (ch === "$" && command[i + 2] !== "(")) && next === "(")) {
        substitution();
        out.push("$");
        start = false;
      } else if (ch === "(" && next === "(" && (start || command[i - 1] === "$")) {
        // Arithmetic, kept as written: its `<<` and `#` are operators.
        let open = 0;
        let end = i;
        for (; end < command.length; end++) {
          if (command[end] === "(") open++;
          else if (command[end] === ")" && --open === 0) break;
        }
        out.push(command.slice(i, end + 1));
        i = end + 1;
        start = false;
      } else if (ch === "<" && next === "<" && command[i + 2] !== "<") {
        HEREDOC_WORD.lastIndex = i + 2;
        const m = HEREDOC_WORD.exec(command);
        if (m) heredocs.push({ delim: m[2]!.replace(/'([^']*)'|"([^"]*)"|\\(.)/g, "$1$2$3"), tabs: m[1] === "-", literal: /['"\\]/.test(m[2]!) });
        dropDescriptor();
        i = m ? HEREDOC_WORD.lastIndex : i + 2;
        out.push(" ");
        word = out.length;
        start = true;
      } else if (!braces && (ch === "<" || ch === ">" || (ch === "&" && next === ">"))) {
        dropDescriptor();
        do i++; while ("<>&|".includes(command[i] ?? " "));
        while (command[i] === " " || command[i] === "\t") i++;
        target(close);
        out.push(" ");
        word = out.length;
        start = true;
      } else if (ch === "\n" && heredocs.length) {
        const opened = misses < HEREDOC_MISS_MAX ? heredocs : [];
        const run = SHELL_ON_LINE.test(command.slice(lineStart, i));
        heredocs = [];
        let after = i + 1;
        for (const h of run ? [] : opened) {
          const end = heredocEnd(command, after, h);
          if (!end) { misses++; break; }
          for (i = after; !h.literal && i < end.body; i++) {
            if (command[i] === "\\") i++;
            else if (command[i] === "`" || (command[i] === "$" && command[i + 1] === "(")) { substitution(); i--; }
          }
          after = end.next;
        }
        out.push("\n");
        i = lineStart = after;
        word = out.length;
        start = true;
      } else {
        if (ch === "(") depth++;
        else if (ch === ")") depth--;
        else if (ch === "{" && command[i - 1] === "$") braces++;
        else if (ch === "}" && braces) braces--;
        else if (ch === "\n") lineStart = i + 1;
        out.push(ch);
        i++;
        start = WORD_END.includes(ch);
        if (start) word = out.length;
      }
    }
    return out.join("");
  };

  const main = code();
  return [main, ...substituted];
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

type Wrapper = { values?: readonly string[]; operand?: true };

/** The words, and their options that take the next word, known to the reading as written. It also takes a
 *  here-document's text for commands, so a word added here refuses more of what is only text: new ones go in
 *  WRAPPERS, which only the reading as bash reads uses. */
const WRITTEN_WRAPPERS: Record<string, Wrapper> = {
  env: { values: ["-u", "--unset", "-C", "--chdir"] },
  nice: { values: ["-n"] },
  command: {}, builtin: {}, exec: {}, nohup: {}, time: {},
};

/** Words that run a later one as the program: `values` are their options that take the next word, `operand` says one
 *  word comes before the program (a duration, a lock file, a function's name). The shell's words in front of a
 *  command are among them. */
const WRAPPERS: Record<string, Wrapper> = {
  ...WRITTEN_WRAPPERS,
  sudo: { values: ["-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-U", "-R", "-T", "--user", "--group"] },
  timeout: { values: ["-k", "-s", "--kill-after", "--signal"], operand: true },
  flock: { values: ["-w", "-E", "--timeout", "--conflict-exit-code"], operand: true },
  stdbuf: { values: ["-i", "-o", "-e"] },
  exec: { values: ["-a"] },
  function: { operand: true },
  setsid: {}, coproc: {},
  "!": {}, "{": {}, if: {}, then: {}, else: {}, elif: {}, while: {}, until: {}, do: {},
  $: {}, // what a substitution in front of a command leaves (shellReading)
};

/** Skip what precedes the program word: `NAME=value` assignments and the wrapper commands above, in any
 *  order and depth (`env A=1 command git ...`). Returns the index of the program word, or -1 when the
 *  segment is a lookup rather than a run (`command -v git`) or uses a form this parser does not follow
 *  (`env -S "git add -A"`): those are reported as unknown so the caller can decide. */
function programIndex(tokens: string[], asBash: boolean): number | "unknown" {
  const table = asBash ? WRAPPERS : WRITTEN_WRAPPERS;
  let i = 0;
  while (i < tokens.length) {
    const t = tokens[i]!;
    if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(t)) { i++; continue; }
    const known = Object.hasOwn(table, t);
    // As written, a name every object has (`constructor`) is skipped like a wrapper, as it always was.
    if (!known && (asBash || !(t in table))) return i;
    const wrapper = known ? table[t]! : {};
    i++;
    while (i < tokens.length && tokens[i]!.startsWith("-") && tokens[i] !== "-") {
      const o = tokens[i]!;
      if (o === "--") { i++; break; }
      if ((o === "-v" || o === "-V") && (asBash ? t === "command" : known && !wrapper.values)) return -1; // `command -v git`: a lookup, runs nothing
      if (t === "env" && (o === "-S" || o.startsWith("--split-string") || (o.startsWith("-") && !o.startsWith("--") && o.includes("S")))) return "unknown";
      i += wrapper.values?.includes(o) ? 2 : 1;
    }
    if (wrapper.operand) i++;
  }
  return -1;
}

/** The script a `bash -c` style call runs, or null. It is the first word after the options; words after a script
 *  file's name are that script's own. */
function shellScript(tokens: string[]): string | null {
  const at = programIndex(tokens, true);
  if (at === "unknown" || at < 0 || !/(^|[/\\])(bash|sh|zsh|dash|ksh)(\.exe)?$/.test(tokens[at] ?? "")) return null;
  let run = false;
  for (let i = at + 1; i < tokens.length; i++) {
    const t = tokens[i]!;
    if (t === "--") return run ? (tokens[i + 1] ?? null) : null;
    if (!/^[-+]./.test(t)) return run ? t : null;
    if (/^-[A-Za-z]*c[A-Za-z]*$/.test(t)) run = true;
    if (/^[-+][A-Za-z]*[oO]$/.test(t) || t === "--rcfile" || t === "--init-file") i++; // `-euo pipefail`
  }
  return null;
}

/** Locate the git subcommand in a token list: skip assignments and wrapper commands, require a git
 *  program token, then skip global options. Returns the subcommand and its arguments, or null. A git
 *  run behind a wrapper form this parser does not follow is returned as `sub: "?"`, which the caller
 *  treats as a sweep: an unclassifiable git call must not slip past the gate. */
function gitInvocation(tokens: string[], asBash: boolean): { sub: string; args: string[]; dir?: string } | null {
  const at = programIndex(tokens, asBash);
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
 *  `git add -u -- src/mine.ts` is weighed against src/mine.ts alone. A path the shell has yet to expand
 *  (`$`, `{a,b}`, a leading `~`) names nothing the gate can weigh, so under `-A` or `-u` it counts as the
 *  whole tree; without them it stays no sweep, as in `for f in *.ts; do git add "$f"; done`. Only the reading
 *  that follows bash (`asBash`) applies this: as written, a redirection or a comment is a path too. */
function classifyAdd(args: string[], asBash: boolean): { kind: SweepKind; paths?: string[] } | null {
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
  const unexpanded = asBash && paths.some((p) => p.includes("$") || p.includes("{") || p.startsWith("~"));
  return paths.length && !unexpanded ? { kind, paths } : { kind };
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

/** The sweeping git calls among `segments`, read as written or as bash reads them; only the latter follows the
 *  newer wrapper words and `-c`. A script a segment hands a shell with `-c` goes to `run`. */
function sweepsIn(segments: string[], asBash: boolean, run: (script: string) => void): GitSweep[] {
  const out: GitSweep[] = [];
  for (const segment of segments) {
    const tokens = tokenize(segment);
    const script = asBash ? shellScript(tokens) : null;
    if (script !== null) { run(script); continue; }
    const inv = gitInvocation(tokens, asBash);
    if (!inv) continue;
    const add = inv.sub === "add" ? classifyAdd(inv.args, asBash) : null;
    const kind = add?.kind ?? (inv.sub === "commit" ? classifyCommit(inv.args) : inv.sub === "stash" ? classifyStash(inv.args) : inv.sub === "?" ? "add-all" : null);
    if (kind) out.push({ kind, text: segment, ...(inv.dir ? { dir: inv.dir } : {}), ...(add?.paths ? { paths: add.paths } : {}) });
  }
  return out;
}

/** Every sweeping git call in `command`, with the segment text it came from. The command is read as written and
 *  again as bash reads it (shellReading), and what either reading finds counts: the second can only add. A call both
 *  find counts once. */
export function gitSweeps(command: string): GitSweep[] {
  const out: GitSweep[] = [];
  const scripts = new Set([command]);
  let room = 4 * command.length; // bounds the `-c` scripts read, however deep they nest
  const run = (script: string): void => {
    if (script.length <= room && !scripts.has(script)) { room -= script.length; scripts.add(script); }
  };
  const key = (s: GitSweep): string => JSON.stringify([s.kind, s.dir, s.paths]);
  for (const script of scripts) { // grows as it is walked
    const written = sweepsIn(splitSegments(script), false, run);
    let read: GitSweep[] = [];
    try { read = sweepsIn(shellReading(script).flatMap(splitSegments), true, run); }
    catch { /* nested past the stack: the reading as written stands */ }
    const counts = new Map<string, number>();
    for (const s of written) {
      out.push(s);
      counts.set(key(s), (counts.get(key(s)) ?? 0) + 1);
    }
    for (const s of read) {
      const n = counts.get(key(s)) ?? 0;
      if (n) counts.set(key(s), n - 1);
      else out.push(s);
    }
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
