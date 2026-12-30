// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/command_words.ts - P-POLICY.2 (ADR-0841): a command line as the words a shell would pass, and which
// program they start. Pure, no I/O. The command classifier (exec_policy.ts) and the remote lanes
// (controller/remote_policy.ts) both read commands through this file, so they cannot disagree about a word.
//
// It is not a shell: it expands nothing. Every word carries how well it is known (`Level`), and each caller decides
// how much of that it accepts. It never throws, and it reads its input once, from left to right.

/** How well a word is known. 0: plain text, quotes and globs. 1: also one of the forms a shell passes on as text or
 *  as a path (`~/x`, `stash@{0}`, an escape inside double quotes, `\(`). 2: holds a `"$NAME"`, so it is ONE word of
 *  unknown text. 3: anything else a shell would interpret. */
export type Level = 0 | 1 | 2 | 3;

export interface Word {
  text: string;
  level: Level;
  /** Offset in `text` of the first `$NAME`, or -1. */
  varAt: number;
  /** Offset in `text` of the first quoted character, or -1. */
  quotedAt: number;
  /** A glob that can turn into an option: it starts the word, or stands in a word that starts with "-". */
  glob: boolean;
  /** Holds the output of a command (`$(...)`, backticks); `cmds.slice(from, to)` are the commands. */
  sub: boolean;
  from: number;
  to: number;
  /** Holds a file made from a command (`<(...)`). */
  proc: boolean;
}

export interface Cmd {
  words: Word[];
  /** Its standard input is the output of another command. */
  piped: boolean;
  /** A "(" follows its words: an argument to PowerShell (`iex (...)`). */
  group: boolean;
  /** Files it is redirected to (`>`), files it reads (`<`), and text it is given (`<<<`). */
  into: Word[];
  from: Word[];
  here: Word[];
  /** The line from its last `<<` on, or "". */
  doc: string;
}

export interface Line {
  /** Every simple command, those inside groups and substitutions included. */
  cmds: Cmd[];
  /** More than one plain command: an operator, a group, a substitution, a line break or an output redirect. */
  compound: boolean;
  /** A quote or a group that never ends, or a redirect to nothing. */
  unclosed: boolean;
  /** Holds a `<<` document, whose lines are read here as if they were commands. */
  heredoc: boolean;
  /** Nested deeper than this reader follows; the rest was not read. */
  deep: boolean;
  /** Has a comment or an escaped character, which only a POSIX shell reads this way. */
  posix: boolean;
  /** Start and end of each closed quoted text and each escaped character. In order when `compound` is false. */
  quoted: [number, number][];
}

const MAX_NESTING = 32;
/** Characters an unquoted word may hold and still be read as written. Globs are allowed: they match under the
 *  directory the word names. `^` is literal to a shell (`HEAD^`). */
const BARE_CHAR = /[A-Za-z0-9_@%+=:,.\/*?[\]^-]/;
/** What follows `$` when it starts an expansion (`$HOME`, `${x}`, `$(...)`, `$1`, `$?`); any other `$` is text. */
const EXPANDS = /[A-Za-z_{([0-9@*#?$!-]/;
/** A single character that is text after an unquoted backslash. */
const PLAIN_ESCAPE = /^[()[\];*?! ]$/;
const PLAIN_VARIABLE = /\$(?:[A-Za-z_][A-Za-z0-9_]*|\{[A-Za-z_][A-Za-z0-9_]*\})/y;
/** Braces a shell leaves alone: no comma and no range (`{}`, `stash@{0}`). */
const LITERAL_BRACES = /\{[A-Za-z0-9_]*\}/y;
const OPENS = new Set(["{", "if", "while", "until", "for", "case", "select"]);
const CLOSES = new Set(["}", "fi", "done", "esac"]);
const CONTINUES = new Set(["!", "then", "do", "else", "elif", "coproc", "function"]);

const matchAt = (re: RegExp, s: string, at: number): string | null => { re.lastIndex = at; return re.exec(s)?.[0] ?? null; };

/** Read `src`. `piped` says the whole line gets its standard input from another command. */
export function readLine(src: string, piped = false): Line {
  const out: Line = { cmds: [], compound: false, unclosed: false, heredoc: false, deep: false, posix: false, quoted: [] };
  let i = 0;
  let singleOpen = false; // no closing single quote follows, so the search runs once

  const list = (end: string, stdin: boolean, depth: number): void => {
    if (depth > MAX_NESTING) { out.deep = true; i = src.length; return; }
    const outer: boolean[] = []; // the stdin of each open `while ... done`, `{ ... }` and so on
    let base = stdin;
    const fresh = (p: boolean): Cmd => ({ words: [], piped: p, group: false, into: [], from: [], here: [], doc: "" });
    let cmd = fresh(base);
    let word: Word | null = null;
    let slot: Word[] | null = null; // where the next word goes when it follows a redirect
    const open = (): Word => (word ??= { text: "", level: 0, varAt: -1, quotedAt: -1, glob: false, sub: false, from: 0, to: 0, proc: false });
    const add = (text: string, level: Level): void => { const w = open(); w.text += text; if (level > w.level) w.level = level; };
    const endWord = (): void => {
      const w = word;
      word = null;
      if (!w) return;
      if (slot) { slot.push(w); slot = null; return; }
      if (!cmd.words.length && w.quotedAt < 0) {
        if (OPENS.has(w.text)) { outer.push(base); base = cmd.piped; out.compound = true; return; }
        if (CLOSES.has(w.text)) { base = outer.pop() ?? base; out.compound = true; return; }
        if (CONTINUES.has(w.text)) { out.compound = true; return; }
      }
      cmd.words.push(w);
    };
    const endCmd = (nextPiped: boolean): void => {
      endWord();
      if (slot) out.unclosed = true;
      slot = null;
      if (cmd.words.length || cmd.into.length || cmd.from.length || cmd.here.length) out.cmds.push(cmd);
      cmd = fresh(nextPiped);
    };
    /** The commands of a substitution that starts at `start`, whose body starts at `body`. */
    const nested = (start: number, body: number, close: string, gets: boolean): Word => {
      const w = open();
      const from = out.cmds.length;
      i = body;
      list(close, gets, depth + 1);
      add(src.slice(start, i), 3);
      if (!w.sub && !w.proc) w.from = from;
      w.to = out.cmds.length;
      out.compound = true;
      return w;
    };
    /** Ends the word before a redirect: the `2` of `2>` belongs to it. A longer number or a `{name}` is read
     *  differently by different shells. */
    const beforeRedirect = (): void => {
      if (word && word.quotedAt < 0) {
        if (word.level === 0 && /^\d{1,9}$/.test(word.text)) word = null;
        else if (/^(\d+|\{\w+\})$/.test(word.text)) word.level = 3;
      }
      endWord();
      if (slot) out.unclosed = true; // the redirect before this one names no file
    };
    const redirect = (into: Word[]): void => { beforeRedirect(); slot = into; };

    while (i < src.length) {
      const ch = src[i]!;
      const next = src[i + 1] ?? "";
      if (ch === end) { endCmd(false); i++; return; }
      if (ch === "\n" || ch === "\r" || ch === ";") { out.compound = true; endCmd(base); i++; continue; }
      if (ch === " " || ch === "\t") { endWord(); i++; continue; }
      if (ch === "#" && !word) { // a comment, up to the line feed
        out.posix = true;
        const stops = [src.indexOf("\n", i), end === "`" ? src.indexOf("`", i) : -1].filter((at) => at >= 0);
        i = Math.min(src.length, ...stops);
        continue;
      }
      if (ch === "'") {
        const close = singleOpen ? -1 : src.indexOf("'", i + 1);
        const w = open();
        if (w.quotedAt < 0) w.quotedAt = w.text.length;
        if (close < 0) { singleOpen = true; out.unclosed = true; add(src.slice(i + 1), 3); i = src.length; break; }
        add(src.slice(i + 1, close), 0);
        out.quoted.push([i, close + 1]);
        i = close + 1;
        continue;
      }
      if (ch === '"') {
        const w = open();
        if (w.quotedAt < 0) w.quotedAt = w.text.length;
        const start = ++i;
        while (i < src.length && src[i] !== '"') {
          const c = src[i]!;
          const after = src[i + 1] ?? "";
          if (c === "\\" && /[$`"\\\n]/.test(after)) { add(after === "\n" ? "" : after, after === "\n" ? 3 : 1); i += 2; continue; }
          if (c === "`") { nested(i, i + 1, "`", false).sub = true; continue; }
          if (c === "$" && after === "(") { nested(i, i + 2, ")", false).sub = true; continue; }
          if (c === "$" && EXPANDS.test(after)) {
            const name = matchAt(PLAIN_VARIABLE, src, i);
            if (name && w.varAt < 0) w.varAt = w.text.length;
            add(name ?? c, name ? 2 : 3);
            i += name?.length ?? 1;
            continue;
          }
          add(c, 0);
          i++;
        }
        if (i >= src.length) { out.unclosed = true; add("", 3); } else out.quoted.push([start - 1, i + 1]);
        // Quoted text over several lines is one word only when the shell has nothing to replace in it.
        const body = src.slice(start, i);
        if (/[\n\r]/.test(body) && /[$`\\]/.test(body)) { out.compound = true; add("", 3); }
        i++;
        continue;
      }
      if (ch === "\\" && next === "\n") { // the line goes on: no text, and no end of a word
        out.compound = true;
        if (word) add("", 3);
        i += 2;
        continue;
      }
      if (ch === "\\") {
        const plain = PLAIN_ESCAPE.test(next);
        const w = open();
        if (plain) { out.posix = true; out.quoted.push([i, i + 2]); if (w.quotedAt < 0) w.quotedAt = w.text.length; }
        add(next, plain ? 1 : 3);
        if (next === "\r") out.compound = true;
        i += 2;
        continue;
      }
      if (ch === "`") { nested(i, i + 1, "`", false).sub = true; continue; }
      if (ch === "$") {
        if (next === "(") { nested(i, i + 2, ")", false).sub = true; continue; }
        // The `$` before a quote is not part of the word.
        if (next === "'" || next === '"') add("", 3); else add(ch, EXPANDS.test(next) ? 3 : 1);
        i++;
        continue;
      }
      if (ch === "|") {
        out.compound = true;
        if (next === "|") { endCmd(base); i += 2; } else { endCmd(true); i += next === "&" ? 2 : 1; }
        continue;
      }
      if (ch === "&") {
        out.compound = true;
        if (next === ">") endWord(); else endCmd(base);
        i += next === "&" ? 2 : 1;
        continue;
      }
      if (ch === "(") {
        const gets: boolean = cmd.piped;
        cmd.group = true;
        out.compound = true;
        endCmd(base);
        i++;
        list(")", gets, depth + 1);
        continue;
      }
      if (ch === ")") { out.compound = true; endCmd(base); i++; continue; }
      if (ch === "<" || ch === ">") {
        if (next === "(") { nested(i, i + 2, ")", ch === ">").proc = true; continue; }
        if (src.startsWith("<<<", i)) { redirect(cmd.here); i += 3; continue; }
        if (next === "&") {
          out.compound = true;
          if (src[i + 2] === "-") { beforeRedirect(); i += 3; continue; } // complete as it is: a new word follows
        }
        if (ch === "<" && next === "<") { out.heredoc = out.compound = true; redirect([]); cmd.doc = src.slice(i); i += 2; continue; }
        if (ch === "<" && next !== ">") { redirect(cmd.from); i += next === "&" ? 2 : 1; continue; }
        out.compound = true;
        redirect(cmd.into);
        i += next === ">" || next === "|" || next === "&" ? 2 : 1;
        continue;
      }
      if (ch === "{") {
        const literal = matchAt(LITERAL_BRACES, src, i);
        add(literal ?? ch, literal ? 1 : 3);
        i += literal?.length ?? 1;
        continue;
      }
      if (ch === "~") {
        // `~` expands only at the start of a word or after `=` / `:`; elsewhere it is text (`HEAD~1`).
        const before = open().text;
        const mid = before !== "" && !/[=:]$/.test(before);
        add(ch, mid ? 0 : next === "" || /[\/\s]/.test(next) ? 1 : 3);
        i++;
        continue;
      }
      if (ch === "*" || ch === "?" || ch === "[") { const w = open(); if (w.text === "" || w.text[0] === "-") w.glob = true; }
      add(ch, BARE_CHAR.test(ch) ? 0 : ch === "}" || /\s/.test(ch) ? 3 : 1);
      i++;
    }
    if (end) out.unclosed = true;
    endCmd(false);
  };
  list("", piped, 0);
  return out;
}

/** The command as the words a shell would pass, quotes removed, or null when any of it needs interpreting: an
 *  expansion, a redirect, an escape, a brace, a leading tilde, a second command. */
export function plainWords(cmd: string): string[] | null {
  const line = readLine(cmd);
  const [only, ...more] = line.cmds;
  if (line.compound || line.unclosed || line.posix || more.length) return null;
  if (!only) return [];
  if (only.from.length || only.here.length || only.words.some((w) => w.level > 0)) return null;
  return only.words.map((w) => w.text);
}

/** basename without a path or `.exe` suffix, lowercased. `/usr/bin/RM` is `rm`. */
export function baseName(word: string): string {
  const b = word.slice(Math.max(word.lastIndexOf("/"), word.lastIndexOf("\\")) + 1);
  return b.replace(/\.exe$/i, "").toLowerCase();
}

/** A word that sets a variable for the command after it. */
export const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*(\[[^\]]*\])?\+?=/;
/** Variables that change how output looks, not what runs. */
const HARMLESS_ASSIGNMENT = /^(LANG|LC_[A-Z]+|CI|NO_COLOR|FORCE_COLOR|CLICOLOR|TZ|NODE_ENV)=[A-Za-z0-9_.,:@+-]*$/;
/** Programs that start the command given as their arguments, in the same place and with the same input. */
export const WRAPPERS = new Set(["env", "command", "nice", "time", "nohup", "stdbuf", "setsid", "exec"]);
const SYSTEM_PROGRAM = /^(\/bin|\/usr\/bin|\/usr\/local\/bin|\/sbin|\/usr\/sbin|\/opt\/homebrew\/bin)\/[^\/\\]+$/;
const WINDOWS_PROGRAM = /^[a-z]:[\\/]windows[\\/](system32|syswow64)[\\/][^\\/]+$/i;

/** True when `word` names a program without a path, or by its path in a system folder. A drive letter names one only
 *  on Windows; elsewhere `c:/windows/...` is a folder below the current one. */
const isSystemProgram = (word: string, windows: boolean): boolean =>
  !/[\\/]/.test(word) || SYSTEM_PROGRAM.test(word) || (windows && WINDOWS_PROGRAM.test(word));

export interface Resolved {
  /** Index of the program's word, or -1 when there is none or it cannot be told. */
  at: number;
  /** A wrapper was given an option or an unknown word: the program is one of the words from here on. Else -1. */
  after: number;
  /** Only harmless variables are set, and each program on the way is named plainly or in a system folder. */
  plain: boolean;
}

/** Which word is the program: leading `NAME=value` words and the wrappers are stepped over. */
export function resolveProgram(words: readonly Word[], windows = false): Resolved {
  let i = 0;
  let plain = true;
  const assignments = (): void => {
    for (; i < words.length; i++) {
      const w = words[i]!;
      const name = ASSIGNMENT.exec(w.text)?.[0];
      if (!name) return;
      if (w.level > 0 || (w.quotedAt >= 0 && w.quotedAt < name.length) || !HARMLESS_ASSIGNMENT.test(w.text)) plain = false;
    }
  };
  assignments();
  while (i < words.length && WRAPPERS.has(baseName(words[i]!.text))) {
    if (!isSystemProgram(words[i]!.text, windows)) plain = false;
    i++;
    assignments();
    if (i < words.length && (words[i]!.text.startsWith("-") || words[i]!.level > 1)) return { at: -1, after: i, plain: false };
  }
  if (i >= words.length) return { at: -1, after: -1, plain: false };
  return { at: i, after: -1, plain: plain && isSystemProgram(words[i]!.text, windows) };
}

/** Programs that are a programming language or take a script that can write files and start programs. */
const SCRIPT_PROGRAMS = new Set(["awk", "gawk", "mawk", "nawk", "sed", "gsed"]);
/** git options that name a program to run. */
export const GIT_RUNS_PROGRAM = /^(--exec|--ext-diff|--textconv|--upload-pack|--receive-pack|--open-files-in-pager|-x$|-O)/;

/** For a caller that lets a command run with no human near: why these words are not one plainly named program, or a
 *  git subcommand on `gitAllowed` in its plain form. Null when they are. */
export function notPlainlyNamed(words: readonly string[], gitAllowed: ReadonlySet<string>): string | null {
  const argv0 = words[0] ?? "";
  if (ASSIGNMENT.test(argv0)) return "sets an environment variable for the command";
  if (argv0.includes("/")) return "names its program by path";
  const prog = baseName(argv0);
  if (WRAPPERS.has(prog)) return `runs its command through ${prog}`;
  if (SCRIPT_PROGRAMS.has(prog)) return `${prog} runs a script that can write files and start programs`;
  if (prog !== "git") return null;
  const sub = (words[1] ?? "").toLowerCase();
  if (!sub || sub.startsWith("-")) return "git with an option before its subcommand";
  if (!gitAllowed.has(sub)) return `git ${sub} can reach a remote, write configuration or start a program`;
  const runs = words.slice(1).find((a) => GIT_RUNS_PROGRAM.test(a));
  return runs ? `git ${sub} ${runs} names a program to run` : null;
}
