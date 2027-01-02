// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/exec_policy.ts
//
// P-EXEC.1 (ADR-0066): per-action approval for the agent's exec tools (bash + eval) — defense in depth
// ON TOP OF the in-process scanner. The scanner catches MALFORMED/hidden content; it does NOT catch a
// perfectly well-formed destructive command (`rm -rf`, `curl … | sh`, `dd`, `sudo`, `git reset --hard`).
// Those are exactly the actions a security/provenance product must put a human in front of.
//
// Mirrors egress_policy.ts (a pure verdict + pure apply + thin persistence + fail-closed), adding a risk
// CLASSIFIER so we don't nag on read-only commands. The five dialog choices map to an ExecChoice:
//   allow-once    → approve, remember nothing.
//   allow-turn    → approve + auto-allow matching risky calls for the REST OF THIS TURN (in-memory only;
//                   NEVER written to disk; the backend holds the turn-scope set, not this store).
//   allow-program → approve + auto-allow this argv0 (`git`, `npm`, …) from now on (persisted).
//   danger        → auto-allow ALL exec from now on. A SEPARATE toggle from egress danger-mode.
//   deny          → block, no persistence.
//
// A command is rated by the words a shell would pass, quotes removed (command_words.ts, ADR-0841).
// Fail-closed: anything unparseable / compound-ambiguous / simply unknown is classified RISKY; a
// catastrophic ALWAYS_PROMPT set (sudo, rm -rf, pipe-to-shell, dd/mkfs, fork bomb, git reset --hard /
// clean -f / push --force) prompts despite a standing program allow or this-turn scope. Full auto (danger mode;
// a T4 loop dial; Fleet full auto-mode) runs it too: P-AUTO.FULL1 (ADR-0639). Only managed policy stops full auto.

import { isRuled } from "../harness/omp/web_targets.ts";
import type { DialRow } from "./goal_dial.ts"; // P-GOAL.DIAL2 (ADR-0866)
import { existsSync, readFileSync } from "node:fs";
import { readStoreFile, writeStoreFile } from "./network_whitelist.ts";
import { changePolicy } from "./policy_lock.ts";
import { homedir } from "node:os";
import { join, posix } from "node:path";
import { baseName, type Cmd, GIT_RUNS_PROGRAM, type Line, readLine, type Resolved, resolveProgram, type Word, WRAPPERS } from "./command_words.ts";
import { EVERY_PROGRAM, isRiskTier, managedPolicyNow, type ManagedExecPolicy, policyList, type RiskTier, TIER_ORDER } from "./managed_config.ts";

export type { RiskTier } from "./managed_config.ts";

const FILE = join(homedir(), ".omp", "lucid-exec.json");

export type ExecChoice = "allow-once" | "allow-turn" | "allow-program" | "danger" | "deny";
export type ExecVerdict = "allow" | "prompt" | "block";
export type ExecRisk = "safe" | "risky";

export interface ExecStore {
  dangerMode?: boolean;      // global allow-all exec (SEPARATE from egress danger mode)
  allowPrograms?: string[];  // argv0 programs auto-allowed
  denyPrograms?: string[];   // argv0 programs that may NEVER be auto-allowed (managed denylist) — always prompt/block
}

/** The result of classifying a single shell command. Pure; no I/O. */
export interface ExecClass {
  risk: ExecRisk;          // safe → auto-approve in Agent (still scanned); risky → gate
  tier: RiskTier;          // graded ladder T0-T4 (ADR-0067) — what the unattended loop dial reads
  key: string | null;      // argv0 to pin via allow-program, or null for a compound/unparseable command
  alwaysPrompt: boolean;   // catastrophic — never silenceable by a standing allow or danger mode
  reason: string;          // short human-readable why (for the dialog + audit)
  /** The programs the managed denylist is checked against, whether or not `key` can be pinned: the one the first
   *  command starts, or each word that may be it. */
  programs: string[];
  /** True when the text holds more than one command or redirects one, so no single program stands for it. */
  compound?: true;
  /** A call of the debugger: it starts a program under it, or acts in the session that has one. */
  debug?: "start" | "session";
}

// ── the classifier (the over-tested keystone, like the scanner) ──────────────────────────────────────

// Read-only programs that auto-approve when invoked WITHOUT a dangerous flag and WITHOUT shell control
// operators. Conservative on purpose — an unknown program is risky, not safe.
const SAFE_PROGRAMS = new Set([
  "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "rg", "ag", "pwd", "echo", "printf",
  "wc", "which", "type", "file", "stat", "true", "false", "dirname", "basename", "realpath",
  "readlink", "date", "whoami", "id", "uname", "hostname", "df", "du", "tree", "env", "find", "sort",
]);

/** True when `arg` is the long option `--full`, or a shortened spelling of at least `min` letters, with or without
 *  `=value`. `min` is the shortest spelling no other option of that program shares. */
function isLong(arg: string, full: string, min: number): boolean {
  if (!arg.startsWith("--")) return false;
  const name = arg.slice(2).split("=", 1)[0]!;
  return name.length >= min && full.startsWith(name);
}

/** `date` prints the time only in these forms; every other word can set the clock. */
function dateTier(args: readonly string[]): RiskTier | null {
  const keepsClock = args.some((a) => /^-[uRn]*j/.test(a)); // BSD: -j never sets
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a.startsWith("+") || /^-[uRjn]+$/.test(a) || /^-u?I/.test(a)) continue;
    if (/^--(utc|universal|rfc-email|rfc-2822|debug|help|version)$/.test(a) || /^--(iso-8601|rfc-3339|date|reference)(=|$)/.test(a)) {
      if (a === "--date" || a === "--reference" || a === "--rfc-3339") i++;
      continue;
    }
    const value = /^-[uRjn]*[drv](.*)$/s.exec(a);
    if (value) { if (!value[1]) i++; continue; }
    if (keepsClock && (a === "-f" || !a.startsWith("-"))) continue;
    return "T3";
  }
  return null;
}

/** Read-only programs with an option that starts a program (T3), changes the machine (T3) or writes a file (T1). Each
 *  rule returns the tier of the call, or null when it only reads. Options are looked for in every word: an option may
 *  follow the operands. */
const OPTION_RULES = new Map<string, (args: readonly string[], windows: boolean) => RiskTier | null>([
  ["find", (args) => (args.some((a) => /^-(delete|exec|execdir|ok|okdir|fprint0?|fprintf|fls)$/.test(a)) ? "T3" : null)],
  ["sort", (args, windows) => args.some((a) => isLong(a, "compress-program", 2)) ? "T3"
    : args.some((a) => /^-[bdfgiMhnRrVcCmszu]*o/.test(a) || isLong(a, "output", 1) || (windows && /^\/o/i.test(a))) ? "T1" : null],
  ["rg", (args) => (args.some((a) => /^--(pre|hostname-bin)(=|$)/.test(a)) ? "T3" : null)],
  ["ag", (args) => (args.some((a) => isLong(a, "pager", 3)) ? "T3" : null)],
  // -R runs tree again in each folder and writes a page there.
  ["tree", (args) => (args.some((a) => /^-[^-]*[oR]/.test(a) || isLong(a, "output", 1)) ? "T1" : null)],
  ["file", (args) => (args.some((a) => /^-[bcdEhiklLNnprsSvzZ0]*C/.test(a) || isLong(a, "compile", 2)) ? "T1" : null)],
  ["date", dateTier],
  ["hostname", (args) => args.every((a) => /^-[fsiIdAayVh]+$/.test(a)
    || /^--(fqdn|long|short|ip-address|all-ip-addresses|domain|all-fqdns|alias|help|version)$/.test(a)) ? null : "T3"],
  // bash's own printf stores its result with -v, and the name it stores to can hold a command.
  ["printf", (args) => (args[0]?.startsWith("-v") ? "T3" : null)],
]);

/** Programs whose words are text, not files to open. */
const TEXT_PROGRAMS = new Set(["echo", "printf", "basename", "dirname", "true", "false"]);
/** A word, or the value of an option, that opens an address: `scheme://...`, or a path that starts with two slashes
 *  or backslashes. For a POSIX shell three slashes or more are the root folder. */
const opensAddress = (a: string, windows: boolean): boolean => {
  const start = a.slice(0, 256);
  return /^(?:-[\w-]*=?)?(?:[a-z][a-z0-9+.-]*:\/\/|[\/\\]{2})/i.test(start) && (windows || !/^(?:-[\w-]*=?)?\/{3}/.test(start));
};
/** The reading programs that omp's own shell has built in. They open omp's internal addresses. */
const OMP_READERS = new Set(["cat", "head", "tail", "ls", "grep", "rg", "wc", "stat", "file", "find", "du", "sort", "readlink", "realpath"]);
/** An internal address of omp that stays on this machine, as a word or as the value of a long option. */
const OMP_LOCAL = /^(?:--[\w-]+=)?(?:skill|rule|local|memory|artifact|agent|history):\/\/(?![\/\\])/;

interface SearchOptions { value: string; gives: string; valueLong: RegExp }
const GREP: SearchOptions = { value: "ABCmdDef", gives: "ef", valueLong: /^(after-context|before-context|context|max-count|directories|devices|binary-files|label|include|exclude|exclude-dir|exclude-from)$/ };
const SEARCHES = new Map<string, SearchOptions>([
  ["grep", GREP], ["egrep", GREP], ["fgrep", GREP],
  ["rg", { value: "ABCEMTdefgjmrt", gives: "ef", valueLong: /^(after-context|before-context|context|max-count|max-depth|max-columns|max-filesize|glob|iglob|type|type-not|threads|encoding|replace|sort|sortr|ignore-file|engine)$/ }],
  // ag reads the number after -A, -B and -C only when there is one.
  ["ag", { value: "GgmpW", gives: "gABC", valueLong: /^(depth|ignore|ignore-dir|max-count|path-to-ignore|workers)$/ }],
]);
const SEARCH_FLAG = /^(ignore-case|no-ignore-case|smart-case|case-sensitive|line-number|no-line-number|files-with-matches|files-without-match|count|count-matches|only-matching|invert-match|word-regexp|line-regexp|fixed-strings|extended-regexp|basic-regexp|perl-regexp|recursive|dereference-recursive|quiet|silent|no-messages|no-filename|with-filename|heading|no-heading|column|hidden|no-ignore|no-ignore-vcs|follow|multiline|multiline-dotall|pcre2|text|null|json|stats|trim|vimgrep|color|colour|no-config|literal|nocolor)$/;

/** Which words of a search are the pattern, so text that looks like an address is not one. The first plain word is
 *  it only when every option is known and none of them gives the pattern. */
function patternWords(prog: string, args: readonly string[]): Set<number> {
  const at = new Set<number>();
  const rule = SEARCHES.get(prog);
  if (!rule) return at;
  let first = -1;
  let given = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a === "--") { if (first < 0) first = i + 1; break; }
    if (!a.startsWith("-") || a === "-") { if (first < 0) first = i; continue; }
    if (a.startsWith("--")) {
      const eq = a.indexOf("=");
      const name = eq < 0 ? a.slice(2) : a.slice(2, eq);
      const takes = name === "regexp" || name === "file" || rule.valueLong.test(name);
      if (name === "regexp") at.add(eq < 0 ? i + 1 : i);
      if (name === "regexp" || name === "file" || !(takes || SEARCH_FLAG.test(name))) given = true;
      if (takes && eq < 0) i++;
      continue;
    }
    for (let j = 1; j < a.length; j++) {
      const c = a[j]!;
      if (rule.gives.includes(c)) given = true;
      if (!rule.value.includes(c)) continue;
      const attached = j + 1 < a.length;
      if (c === "e") at.add(attached ? i : i + 1);
      if (!attached) i++;
      break;
    }
  }
  if (!given && first >= 0) at.add(first);
  return at;
}

// Read-only `git` subcommands. Those in GIT_FORMS are read-only only in the forms that list or get.
const GIT_READONLY = new Set([
  "status", "diff", "log", "show", "branch", "rev-parse", "ls-files", "describe", "blame",
  "cat-file", "remote", "config", "shortlog", "reflog", "tag", "stash", "fetch",
]);

/** A remote given by address or by path, where a plain remote name could stand. */
const isAddress = (a: string): boolean => /[:\/\\]/.test(a) || /^[.~]/.test(a);

/** `git branch` and `git tag` list when they are given nothing, or an option that means "list"; a plain word
 *  is a new name otherwise. */
function gitLists(args: readonly string[], plain: RegExp, listing: RegExp): boolean {
  const takesNext = /^--(sort|format|contains|no-contains|merged|no-merged|points-at)$/;
  let lists = false;
  let names = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (listing.test(a)) lists = true;
    else if (!a.startsWith("-")) names = true;
    else if (!plain.test(a)) return false;
    if (!takesNext.test(a)) continue;
    i++;
    if (args[i]?.startsWith("-")) return false; // read as the value here, but let a person look at it
  }
  return lists || !names;
}

// --prune only drops remote-tracking refs whose branch is gone. Not here: the options that delete tags, move other refs,
// cut the history or write a setting.
const GIT_FETCH_FLAG = /^(-[atknpqv46]+|--(all|append|atomic|dry-run|porcelain|keep|multiple|(no-)?prune|no-tags|tags|(no-)?recurse-submodules(=[a-z-]+)?|quiet|verbose|(no-)?progress|ipv4|ipv6|(no-)?auto-gc|(no-)?auto-maintenance|(no-)?write-fetch-head|(no-)?show-forced-updates|(jobs|negotiation-tip)=.*))$/s;
const GIT_FETCH_VALUE = /^(-j|-o|--(jobs|negotiation-tip|server-option))$/;

/** The read-only forms of the git subcommands that can also change something. True when `args` is one. */
const GIT_FORMS = new Map<string, (args: readonly string[]) => boolean>([
  ["remote", (args) => {
    const [form, ...rest] = args.filter((a, i) => i > 0 || !/^(-v|--verbose)$/.test(a));
    if (form === undefined) return true;
    if (form !== "show" && form !== "get-url") return false;
    return rest.every((a) => (a.startsWith("-") ? /^(-n|--push|--all)$/.test(a) : !isAddress(a)));
  }],
  ["branch", (args) => gitLists(args,
    /^(-[arvi]+|--(all|remotes|verbose|show-current|ignore-case|omit-empty|(no-)?color|(no-)?column|no-abbrev|(sort|format|color|column|abbrev)(=.*)?))$/s,
    /^(-l|--list|--(no-)?(contains|merged)(=.*)?|--points-at(=.*)?)$/s)],
  ["tag", (args) => gitLists(args,
    /^(-i|--(ignore-case|omit-empty|(no-)?color|(no-)?column|(sort|format|color|column)(=.*)?))$/s,
    /^(-l|--list|-n\d*|--(no-)?(contains|merged)(=.*)?|--points-at(=.*)?)$/s)],
  ["stash", ([form]) => form === "list" || form === "show"],
  ["reflog", (args) => !args.some((a) => /^(expire|delete|drop|write)$/.test(a)) && /^(-.*|show|list|exists|HEAD.*|)$/s.test(args[0] ?? "")],
  ["config", (args) => {
    const names: string[] = [];
    let reads = false;
    for (let i = 0; i < args.length; i++) {
      const a = args[i]!;
      // After a setting's name every word is a value to write, one that starts with "-" too.
      if (!a.startsWith("-") || (names.length && names[0] !== "list" && names[0] !== "get")) names.push(a);
      else if (/^(-l|--(list|get|get-all|get-regexp|get-urlmatch|get-color|get-colorbool))$/.test(a)) reads = true;
      else if (/^(-f|--(file|blob|type|default|value|url))$/.test(a)) i++;
      else if (!/^(-z|--(global|system|local|worktree|show-origin|show-scope|show-names|name-only|null|bool|int|bool-or-int|path|(no-)?includes|all|regexp|fixed-value|(file|blob|type|default|value|url)=.*))$/s.test(a)) return false;
    }
    return reads || (names[0] === "get" && names.length > 1) || (names.length === 1 && (names[0] === "list" || names[0]!.includes(".")));
  }],
  ["fetch", (args) => {
    const names: string[] = [];
    for (let i = 0; i < args.length; i++) {
      const a = args[i]!;
      if (!a.startsWith("-")) names.push(a);
      else if (GIT_FETCH_VALUE.test(a)) i++;
      else if (!GIT_FETCH_FLAG.test(a)) return false;
    }
    // After the remote come branch names; `a:b` and `+a` move a branch here.
    // `tag a` stands for a refspec with ":", and a pattern can name refs to delete.
    return !(args.includes("--multiple") ? names : names.slice(0, 1)).some(isAddress) && !names.some((n) => /[:+*?[]|^tag$/.test(n));
  }],
]);

/** git's own options before the subcommand that leave a read-only subcommand read-only. */
const GIT_PLAIN_GLOBAL = /^(--no-pager|-P|--no-optional-locks)$/;
const GIT_GLOBAL_VALUE = /^(-c|--(git-dir|work-tree|namespace|super-prefix|config-env|attr-source))$/;

/** Does this git call name a program to run, in any spelling git accepts? */
function gitRunsProgram(sub: string, args: readonly string[]): boolean {
  if (/^(filter-branch|difftool|mergetool)$/.test(sub)) return true;
  if ((sub === "bisect" && args[0] === "run") || (sub === "submodule" && args.includes("foreach"))) return true;
  return args.some((a) =>
    /(^|=)(ext|fd)::/.test(a) // a remote that is a command
    || (GIT_RUNS_PROGRAM.test(a) && (a !== "-x" || sub === "rebase"))
    || /^-[abpuwzRs]+O/.test(a)
    || isLong(a, "ext-diff", 3) || (a !== "--text" && isLong(a, "textconv", 4)) || isLong(a, "exec", 3)
    || isLong(a, "upload-pack", 3) || isLong(a, "receive-pack", 3) || isLong(a, "open-files-in-pager", 2)
    || (sub === "cat-file" && isLong(a, "filters", 4))
    || (sub === "clone" && (/^-[cu]/.test(a) || isLong(a, "config", 4))));
}

/** The words of a git call that may be files: not a message, not the text of a search, not the value of a setting. */
function gitFiles(sub: string, args: readonly string[]): string[] {
  if (sub === "config") return args.filter((a, i) => a.startsWith("-") || /^(-f|--file)$/.test(args[i - 1] ?? ""));
  if (sub === "grep") { const pattern = patternWords("grep", args); return args.filter((_, i) => !pattern.has(i)); }
  const text = /^(commit|tag|stash|notes|merge)$/.test(sub) ? /^(?:-[a-z]*m|--(?:message|author|trailer)(?:=|$))(.*)$/is
    : /^(log|diff|show|reflog|shortlog)$/.test(sub) ? /^(?:-[SG]|--(?:grep|author|committer|format|pretty)(?:=|$))(.*)$/s : null;
  const files: string[] = [];
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a === "--") return [...files, ...args.slice(i + 1)];
    const value = text?.exec(a);
    if (!value) files.push(a);
    else if (!value[1] && !a.endsWith("=") && !/^--(format|pretty)$/.test(a)) i++; // its text is the next word
  }
  return files;
}

/** `address`: the call reads its input from an address. */
function rateGit(args: readonly string[], address: boolean, windows: boolean): { tier: RiskTier; why: string } {
  let i = 0;
  let other = "";
  let folder = false;
  while (args[i]?.startsWith("-")) {
    const a = args[i]!;
    if (a === "-C") { folder = true; i++; }
    else if (!GIT_PLAIN_GLOBAL.test(a)) { other ||= a; if (GIT_GLOBAL_VALUE.test(a)) i++; }
    i++;
  }
  const sub = (args[i] ?? "").toLowerCase();
  const rest = args.slice(i + 1);
  if (other && sub) return { tier: "T3", why: `git ${other} changes what git runs or where` };
  if (gitRunsProgram(sub, rest)) return { tier: "T3", why: `git ${sub} with an option that can start a program` };
  if (address || [...args.slice(0, i), ...gitFiles(sub, rest)].some((a) => opensAddress(a, windows))) return { tier: "T2", why: `git ${sub} opens an address on another machine` };
  if (GIT_READONLY.has(sub)) {
    if (rest.some((a) => isLong(a, "output", 2))) return { tier: "T1", why: `git ${sub} writes a file` };
    // The settings of the other folder's repository can name programs that git starts.
    if (GIT_FORMS.get(sub)?.(rest) ?? true) return folder ? { tier: "T1", why: `git ${sub} in another folder` } : { tier: "T0", why: `read-only git ${sub}` };
  }
  const tier: RiskTier = /^(push|pull|clone|remote|submodule|fetch)$/.test(sub) ? "T2" : "T1";
  return { tier, why: `git ${sub || "(subcommand)"} may mutate the repo` };
}

// Shell control operators that make a command compound / write-capable → risky and un-pinnable (key=null).
// A line break separates commands too. The classifier looks for these outside quoted text for a POSIX shell, and in
// the whole line for Windows; the remote lanes always look in the whole line.
export const COMPOUND = /[|;&\n\r]|&&|\|\||\$\(|`|>>|>|<\(/;

// Catastrophic commands (T4). Each prompts (interactive) / blocks (unattended) despite a standing program allow
// or this-turn scope; only full auto runs them unasked (ADR-0639), and managed policy can still deny them. Two checks
// run, and either one is enough: the text as written, wherever it stands (`fatalText`), and each program the line
// starts with its words read as a shell reads them (`fatalProgram`).
const WHY = {
  root: "runs as root (sudo/doas)",
  rm: "recursive force-delete (rm -rf)",
  pipe: "pipes downloaded code into an interpreter",
  dd: "raw disk write (dd)",
  mkfs: "formats a filesystem (mkfs)",
  fork: "fork bomb",
  reset: "git reset --hard (discards work)",
  clean: "git clean -f (deletes untracked files)",
  push: "git push --force (rewrites remote history)",
  // #616: the Windows forms. cmd's recursive switches, PowerShell's -Recurse (any abbreviation on Remove-Item and
  // `ri`; at least `-rec` on the aliases rm/rmdir/rd/del/erase, so POSIX `rm -r` keeps its tier), drive formats.
  del: "recursive delete (del /s)",
  rd: "recursive directory delete (rd /s)",
  recurse: "recursive delete (Remove-Item -Recurse)",
  format: "formats a drive (format)",
  disk: "formats or wipes a disk",
  device: "writes to a device",
  nested: "nested too deeply to read",
  size: "too long to read",
} as const;

const FATAL_WORD = /(?:^|\s)(sudo|doas|rmdir|rm|dd|mkfs|git|del|erase|rd|remove-item|ri|format-volume|clear-disk)\b/gi;
const FORK_BOMB = /:\s*\(\s*\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:/;

/** Why `text` is catastrophic as written, quotes and all, or null. Linear: for each word on the list only its first
 *  place in a segment counts, because what follows it includes what follows every later one. */
function fatalText(text: string): string | null {
  return fatalWords(text) ?? (pipesOnlyData(text) ? null : WHY.pipe);
}

/** `fatalText` without the pipe into an interpreter. */
function fatalWords(text: string): string | null {
  if (FORK_BOMB.test(text)) return WHY.fork;
  for (const part of text.split(/[|;&]/)) {
    const after = new Map<string, number>();
    for (const m of part.matchAll(FATAL_WORD)) {
      const w = m[1]!.toLowerCase();
      if (!after.has(w)) after.set(w, m.index + m[0].length);
    }
    if (/(?:^|\s)format(?:\.com)?\s+[a-z]:/i.test(part)) return WHY.format;
    for (const [w, at] of after) {
      const rest = part.slice(at);
      if (w === "sudo" || w === "doas") return WHY.root;
      if (w === "dd") return WHY.dd;
      if (w === "mkfs") return WHY.mkfs;
      if (w === "format-volume" || w === "clear-disk") return WHY.disk;
      if (w === "git") {
        const reset = rest.search(/\breset\b/i), clean = rest.search(/\bclean\b/i), push = rest.search(/\bpush\b/i);
        if (reset >= 0 && /--hard/i.test(rest.slice(reset))) return WHY.reset;
        if (clean >= 0 && /\s-[a-z]*f/i.test(rest.slice(clean))) return WHY.clean;
        if (push >= 0 && /--force|\s-f\b/i.test(rest.slice(push))) return WHY.push;
        continue;
      }
      if (w === "remove-item" || w === "ri") { if (/\s-r/i.test(rest)) return WHY.recurse; continue; }
      if (w === "rm") {
        if (/\s-[a-z]*r/i.test(rest) && /\s-[a-z]*f/i.test(rest)) return WHY.rm;
        // Letters after a dash inside a word count together, when an option stands somewhere too.
        if (/\s-/.test(rest)) for (const m of part.slice(at - 1).matchAll(/(?<=\w)-[a-z]+/gi)) if (/r/i.test(m[0]) && /f/i.test(m[0])) return WHY.rm;
      } else if (/\s\/s\b/i.test(rest)) return w === "del" || w === "erase" ? WHY.del : WHY.rd;
      if (/\s-rec/i.test(rest)) return WHY.recurse;
    }
  }
  return null;
}

/** The interpreters, in one place: every rule about them is built from these two lists. */
const SHELLS = "sh|bash|zsh|dash|ksh|ash|fish";
const INTERPRETERS = `${SHELLS}|python[0-9.]*|node|nodejs|bun|deno|perl|ruby|php`;
const SHELL = new RegExp(`^(${SHELLS})$`);
const INTERPRETER = new RegExp(`^(${INTERPRETERS})$`);
const AWK = /^[gmn]?awk$/;

/** The launchers whose argument is itself a command (#616): a shell's `-c`, `bun exec`, cmd's `/c` or `/k`, PowerShell's
 *  `-Command` (any abbreviation) or `-EncodedCommand`. Returns every text they could run as one. */
function launched(prog: string, rest: readonly string[]): string[] {
  if (SHELL.test(prog)) {
    // Options may stand between -c and its command, some with a value of their own, so every later word counts.
    const i = rest.findIndex((t) => /^-[a-z]*c[a-z]*$/i.test(t) || /^--c/.test(t));
    if (i < 0) return [];
    const attached = /^--c[a-z]*=(.*)$/s.exec(rest[i]!)?.[1];
    return attached === undefined ? rest.slice(i + 1) : [attached];
  }
  if (prog === "bun") {
    const { at } = ownProgram(prog, rest);
    return rest[at] === "exec" ? [rest.slice(at + 1).join(" ")] : [];
  }
  if (prog === "cmd") {
    const m = /(?:^|[\sa-z])\/[ckr]\s*(.*)$/is.exec(rest.join(" "));
    const i = rest.findIndex((t) => /^\/[ckr]$/i.test(t));
    return [...(m ? [m[1]!] : []), ...(i >= 0 ? [rest.slice(i + 1).join(" ")] : [])];
  }
  if (prog === "powershell" || prog === "pwsh") {
    const enc = rest.findIndex((t) => /^[-/]e(c|n(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)?$/i.test(t));
    // -EncodedCommand is base64 of UTF-16LE text: read the command it carries. Else -Command, or the arguments
    // themselves when no -File names a script (5.1 runs them as a command).
    return [enc >= 0 ? Buffer.from(rest[enc + 1] ?? "", "base64").toString("utf16le") : rest.join(" ")];
  }
  return [];
}

/** Programs that start the command in their arguments in another way than WRAPPERS do (their own operands first,
 *  another machine, a container). Every later word is taken as a possible program. */
const RUNNERS = new Set([
  "timeout", "xargs", "watch", "ssh", "chroot", "flock", "parallel", "strace", "ltrace", "ionice", "taskset", "chrt", "unshare",
  "nsenter", "runuser", "su", "busybox", "toybox", "systemd-run", "script", "trap", "builtin", "start", "call", "docker", "podman",
]);
/** The longest command that is read, in UTF-8 bytes. */
const MAX_COMMAND = 64 * 1024;
const MAX_DEPTH = 8;
/** Characters read for one command, all nested texts together, and the most candidates looked at in one place. */
const MAX_READ = 512 * 1024;
const MAX_CANDIDATES = 32;
interface Reading { left: number; seen: Set<string> }

/** Why the command line `text` is catastrophic, or null. `piped`: it reads the output of another command. `line`: the
 *  same text, when the caller has read it already. */
function fatalIn(text: string, piped: boolean, depth: number, ctx: Reading, line?: Line): string | null {
  ctx.left -= text.length + 16; // a text seen before costs too: looking it up is work
  if (depth > MAX_DEPTH || ctx.left < 0) return WHY.nested;
  const id = (piped ? "|" : " ") + text;
  if (ctx.seen.has(id)) return null;
  ctx.seen.add(id);
  const written = fatalText(text);
  if (written) return written;
  // Each segment with its program resolved to a bare name (`/bin/rm`, `env X=1 rm`), #616. Only the program position
  // is rewritten, so a quoted argument (`grep "rm -rf" log`) is not read as a command.
  for (const seg of text.split(/[;&|\r\n]/)) {
    if (/^\s*[\w.-]*\s*$/.test(seg)) continue; // one bare word: read above
    const spans = [...tokenSpans(seg)];
    const { prog, at } = argv0At(spans.map((s) => s.text));
    if (!prog) continue;
    // A segment that starts with its bare program was read as it stands above.
    const why = at === 0 && spans[0]!.text === prog && seg.trimStart().startsWith(prog) ? null : fatalText(prog + seg.slice(spans[at]!.end));
    if (why) return why;
    for (const inner of launched(prog, spans.slice(at + 1).map((s) => s.text))) {
      const hit = fatalIn(inner, false, depth + 1, ctx);
      if (hit) return hit;
    }
  }
  line ??= readLine(text, piped);
  if (line.deep) return WHY.nested;
  for (const cmd of line.cmds) {
    const hit = fatalCommand(cmd, line.cmds, depth, ctx);
    if (hit) return hit;
  }
  // Where a quote never closes, or quotes stand in a `<<` document, the words above may be wrong: read it again with a
  // space for each quote, and, when a quote stands inside a word, with the quotes taken out.
  if (!line.unclosed && !line.heredoc) return null;
  return fatalIn(text.replace(/["'`]/g, " "), piped, depth + 1, ctx)
    ?? (/[\w.+\/-]["'`][\w.+\/-]|["'`]{2}/.test(text) ? fatalIn(text.replace(/["'`]/g, ""), piped, depth + 1, ctx) : null);
}

/** The lines of the document that starts at the `<<` of `doc`, or the rest of the text when its end is not found. */
function documentIn(doc: string): string {
  const mark = /^<<(-?)[ \t]*((?:'[^']*'|"[^"]*"|\\.|[^\s|&;<>()'"\\])+)/.exec(doc);
  const start = doc.indexOf("\n") + 1;
  if (!start) return "";
  const end = mark?.[2]!.replace(/["'\\]/g, "");
  for (let at = start; mark && at < doc.length;) {
    const feed = doc.indexOf("\n", at);
    const stop = feed < 0 ? doc.length : feed;
    const row = doc.slice(at, stop).replace(/\r$/, "");
    if ((mark[1] ? row.replace(/^\t+/, "") : row) === end) return doc.slice(start, at);
    at = stop + 1;
  }
  return doc.slice(start);
}

const DEVICE_OK = /^\/dev\/(null|stdout|stderr|tty|fd\/\d+|shm(\/.*)?)$/s; // /dev/shm is ordinary temp space
function isDevice(path: string): boolean {
  if (!path.includes("/dev")) return false;
  const p = posix.normalize(path);
  return /^\/+dev(\/|$)/.test(p) && !DEVICE_OK.test(p);
}

/** The files a call writes, as far as its options and operands say. */
function writeTargets(prog: string, args: readonly string[]): string[] {
  const values = (short: RegExp | null, long: string, min: number): string[] => args.flatMap((a, i) => {
    const attached = short?.exec(a)?.[1] ?? (isLong(a, long, min) ? a.slice(2).split("=").slice(1).join("=") : undefined);
    return attached === undefined ? [] : [attached || (args[i + 1] ?? "")];
  });
  const operands = (skip?: RegExp): string[] => args.filter((a, i) => !a.startsWith("-") && !skip?.test(args[i - 1] ?? ""));
  switch (prog) {
    case "cp": case "mv": case "install": case "rsync": case "scp":
      return [...values(/^-[a-zA-Z]*t(.*)$/s, "target-directory", 1), ...operands(/^(-[Stmog]|--suffix|--target-directory)$/).slice(-1)];
    case "tee": case "shred": case "truncate": return operands();
    case "sort": return values(/^-[bdfgiMhnRrVcCmszu]*o(.*)$/s, "output", 1);
    case "tree": return values(/^-[^-]*o(.*)$/s, "output", 1);
    case "curl": return values(/^-[a-zA-Z]*o(.*)$/s, "output", 6);
    case "wget": return values(/^-[a-zA-Z]*O(.*)$/s, "output-document", 8);
    case "git": return values(null, "output", 2);
    case "find": return args.filter((_, i) => /^-(fprint0?|fprintf|fls)$/.test(args[i - 1] ?? ""));
    case "sed": return [...(args.some((a) => /^-[nErsuz]*i/.test(a) || isLong(a, "in-place", 2)) ? operands() : []), ...args.flatMap(sedWrites)];
    case "awk": case "gawk": case "mawk": case "nawk":
      return args.flatMap((a) => [...a.matchAll(/>\s*"([^"\n]*)"/g)].map((m) => m[1]!));
    default: return [];
  }
}

/** The files the `w` commands and flags of a sed script name by an absolute path. The name runs to the end of the line. */
const sedWrites = (script: string): string[] =>
  [...script.matchAll(/(?<=^|[^A-Za-z][gpiImMe0-9]{0,4})[wW]\s*(?=\/)/g)].map((m) => script.slice(m.index + m[0].length, m.index + 512).split("\n", 1)[0]!.trim());

/** Why one simple command is catastrophic, or null. `all` holds the commands of its substitutions. */
function fatalCommand(cmd: Cmd, all: readonly Cmd[], depth: number, ctx: Reading): string | null {
  if (cmd.into.some((w) => isDevice(w.text))) return WHY.device;
  const r = resolveProgram(cmd.words);
  if (r.after >= 0) return fatalLater(cmd.words.slice(r.after), cmd, cmd.piped, all, depth, ctx);
  return r.at < 0 ? null : fatalProgram(cmd.words[r.at]!, cmd.words.slice(r.at + 1), cmd, cmd.piped, all, depth, ctx);
}

/** Any of `words` may be the program, or a whole command in one word. */
function fatalLater(words: readonly Word[], cmd: Cmd, piped: boolean, all: readonly Cmd[], depth: number, ctx: Reading): string | null {
  let tried = 0;
  for (let i = 0; i < words.length; i++) {
    const w = words[i]!;
    if (/\s/.test(w.text)) {
      const hit = fatalIn(w.text, piped, depth + 1, ctx);
      if (hit) return hit;
    }
    if (!FATAL_NAME.test(baseName(w.text)) && !GLUED_SWITCHES.test(w.text)) continue;
    if (++tried > MAX_CANDIDATES) return WHY.nested;
    const hit = fatalProgram(w, words.slice(i + 1), cmd, piped, all, depth, ctx);
    if (hit) return hit;
  }
  return null;
}

/** The names `fatalProgram` has a rule for that can apply to a later word. */
const FATAL_NAME = new RegExp(String.raw`^(sudo|doas|rm|rmdir|rd|del|erase|remove-item|ri|dd|mkfs(\..*)?|format(\.com)?|format-volume|clear-disk|git|eval|source|\.|iex|invoke-expression|cmd|powershell|pwsh|cp|mv|install|tee|shred|truncate|sort|sed|[gmn]?awk|${INTERPRETERS})$`);
/** cmd takes its switches without a space (`rd/s/q`). */
const GLUED_SWITCHES = /^(rd|rmdir|del|erase)((?:\/[a-z](?::[^\/\s]*)?)+)$/i;
/** Programs whose output comes from another machine. */
const isDownload = (prog: string): boolean => REACH_OUT.has(prog) || /^(ssh|irm|iwr|invoke-restmethod|invoke-webrequest)$/.test(prog);
/** Does one of these commands bring text from another machine? One that starts its arguments is read word by word. */
const downloadsIn = (cmds: readonly Cmd[]): boolean => cmds.some((c) => {
  const { at } = resolveProgram(c.words);
  const prog = at < 0 ? "" : baseName(c.words[at]!.text);
  if (isDownload(prog)) return true;
  const startsOthers = at < 0 || RUNNERS.has(prog) || SHELL.test(prog) || /^(cmd|powershell|pwsh|eval|sudo|doas)$/.test(prog);
  return startsOthers && c.words.some((w) => w.text.split(/[\s;|&()]+/).some((t) => isDownload(baseName(t))));
});
/** Does the output of a command make up a program's name in this shell code? */
const namesProgramByOutput = (code: string): boolean => readLine(code).cmds.some((c) => {
  const r = resolveProgram(c.words);
  return r.after >= 0 ? c.words.slice(r.after).some((w) => w.sub) : r.at >= 0 && c.words[r.at]!.sub;
});
const STDIN_FILE = /^\/dev\/stdin$|^\/dev\/fd\/|^\/proc\/[^\/]+\/fd\//;

function fatalProgram(word: Word, rest: readonly Word[], cmd: Cmd, piped: boolean, all: readonly Cmd[], depth: number, ctx: Reading): string | null {
  const prog = baseName(word.text);
  const args = rest.map((w) => w.text);
  const has = (re: RegExp): boolean => args.some((a) => re.test(a));
  const inner = (texts: readonly string[]): string | null => {
    for (const t of texts) { const hit = fatalIn(t, piped, depth + 1, ctx); if (hit) return hit; }
    return null;
  };
  const code = (texts: readonly string[]): string | null => {
    for (const t of texts) { const hit = fatalInCode(t, depth + 1, ctx); if (hit) return hit; }
    return null;
  };
  const downloads = (w: Word): boolean => w.sub && downloadsIn(all.slice(w.from, w.to));
  const glued = GLUED_SWITCHES.exec(word.text);
  if (glued && /\/s/i.test(glued[2]!)) return /^r/i.test(glued[1]!) ? WHY.rd : WHY.del;
  if (downloads(word)) return WHY.pipe;
  if (prog === "sudo" || prog === "doas") return WHY.root;
  if (prog === "dd") return WHY.dd;
  if (/^mkfs(\.|$)/.test(prog)) return WHY.mkfs;
  if (prog === "format-volume" || prog === "clear-disk") return WHY.disk;
  if (/^format(\.com)?$/.test(prog) && has(/^[a-z]:/i)) return WHY.format;
  if (prog === "rm" && args.some((a) => /^-[a-z]*r/i.test(a) || isLong(a, "recursive", 1)) && args.some((a) => /^-[a-z]*f/i.test(a) || isLong(a, "force", 1))) return WHY.rm;
  if ((prog === "remove-item" || prog === "ri") && has(/^-r/i)) return WHY.recurse;
  if (/^(rm|rmdir|rd|del|erase)$/.test(prog)) {
    if (has(/^-rec/i)) return WHY.recurse;
    if (prog !== "rm" && args.some((a) => /^(\/[a-z](:[^\/]*)?)+$/i.test(a) && /\/s/i.test(a))) return prog.startsWith("r") ? WHY.rd : WHY.del;
  }
  if (prog === "git") {
    const from = (sub: string): string[] => { const i = args.findIndex((a) => a.toLowerCase() === sub); return i < 0 ? [] : args.slice(i + 1); };
    if (from("reset").some((a) => isLong(a, "hard", 2))) return WHY.reset;
    if (from("clean").some((a) => /^-[a-z]*f/i.test(a) || isLong(a, "force", 1))) return WHY.clean;
    if (from("push").some((a) => /^-[a-z]*f/.test(a) || /^--forc/.test(a) || /^\+/.test(a))) return WHY.push;
  }
  if (writeTargets(prog, args).some(isDevice)) return WHY.device;
  // PowerShell runs what it is given as text: from the pipe, from a group, or as an argument.
  if (prog === "iex" || prog === "invoke-expression") return piped || cmd.group || rest.some((w) => w.proc || downloads(w)) ? WHY.pipe : inner([args.join(" ")]);
  if (prog === "eval") return rest.some((w) => w.proc || downloads(w)) ? WHY.pipe : inner([args.join(" ")]);
  if (prog === "source" || prog === ".") return rest[0]?.proc || (piped && STDIN_FILE.test(args[0] ?? "")) ? WHY.pipe : null;
  if (INTERPRETER.test(prog)) {
    const own = ownProgram(prog, args);
    const read = own.at < 0 ? rest : rest.slice(0, own.at + 1);
    // Code that a command writes: all of it, the name of a program in it, or any part that comes from another machine.
    const written = (w: Word, i: number): boolean => {
      const code = own.code && i === own.at ? w.text : /^-[^=]*=(.*)$/s.exec(w.text)?.[1];
      return w.sub && code !== undefined
        && (/^\s*(\$\(|`).*(\)|`)\s*$/s.test(code) || downloads(w) || (SHELL.test(prog) && namesProgramByOutput(code)));
    };
    if (read.some((w, i) => w.proc || written(w, i))) return WHY.pipe;
    if (!own.found && (piped || cmd.here.some((w) => w.sub) || cmd.from.some((w) => w.proc))) return WHY.pipe;
    const here = cmd.here.map((w) => w.text);
    return inner(launched(prog, args)) ?? (SHELL.test(prog) ? inner(here) : code([...codeOf(prog, args, own), ...here, ...(own.found || !cmd.doc ? [] : [documentIn(cmd.doc)])]));
  }
  if (AWK.test(prog)) return code(args);
  if (prog === "find") {
    const i = args.findIndex((a) => /^-(exec|execdir|ok|okdir)$/.test(a));
    return i < 0 ? null : fatalLater(rest.slice(i + 1), cmd, false, all, depth, ctx);
  }
  // xargs keeps the pipe for itself: the program it starts reads nothing.
  if (RUNNERS.has(prog)) return fatalLater(rest, cmd, piped && prog !== "xargs", all, depth, ctx);
  return inner(launched(prog, args));
}

/** Every pipe into an interpreter in `cmd`: the interpreter's name and its argument tokens up to the next
 *  pipeline or list operator. Quote-aware, so `python -c "import a; b()"` keeps its code as one token. bun, deno and
 *  nodejs are left to the check of the words, so a search for `npm|bun` is not read as a pipe. */
const PIPE_INTO_INTERPRETER = new RegExp(String.raw`\|\s*(?:sudo\s+)?(?!(?:nodejs|bun|deno)\b)(${INTERPRETERS})\b`, "gi");

/** P-FLEET.AUTO1 (ADR-0610): true when every pipe into an interpreter in `cmd` hands it its program some
 *  other way (`-c` / `-e` code, `-m` module, a script file), so what arrives on stdin is DATA. The pattern
 *  exists for `curl … | sh`, where stdin IS the program; it also caught `curl … | python -c "parse it"`, the
 *  most common way an agent reads a JSON or HTML answer, and in Fleet full auto-mode every such call stopped
 *  for a human. Fail-closed: a bare interpreter, `-` or `-s` (read the program from stdin), or code that
 *  evaluates its input (`exec(`/`eval`, a shell `$(...)` or backtick) still counts as the catastrophic form,
 *  and so do more pipes than anyone would read. */
function pipesOnlyData(cmd: string): boolean {
  let pipes = 0;
  for (const m of cmd.matchAll(PIPE_INTO_INTERPRETER)) {
    if (++pipes > MAX_CANDIDATES) return false;
    const words: string[] = [];
    for (const s of tokenSpans(cmd, m.index + m[0].length)) {
      if (/^(\||\|\||&&|;|&)$/.test(s.text)) break;
      // A paired quote is already gone from s.text, so a trailing one closes the string this pipe sits in
      // (`bash -lc 'curl x | sh'`): the interpreter's arguments end there, and a lone quote is no script name.
      let end = s.text.length;
      while (end > 0 && "\"'`)".includes(s.text[end - 1]!)) end--;
      if (end < s.text.length && s.text[end - 1] === "\\") end--;
      const word = s.text.slice(0, end);
      if (word) words.push(word);
      if (word !== s.text || /[;|&]$/.test(s.text) || words.length >= MAX_CANDIDATES) break;
    }
    if (!ownProgram(m[1]!.toLowerCase(), words).found) return false;
  }
  return true;
}

/** The option that is followed by code (`-c`, `-e`; for python also `-m` and a module), alone or in a group. deno has a
 *  subcommand for it. */
const codeFlagOf = (prog: string): RegExp =>
  SHELL.test(prog) ? /^(-[a-z]*c[a-z]*|--command)$/i
    : prog.startsWith("python") ? /^-[a-z]*[cm][a-z]*$/i
    : /^(node|nodejs|bun)$/.test(prog) ? /^(-[a-z]*[ep][a-z]*|--eval|--print)$/i
    : prog === "deno" ? /^eval$/
    : prog === "php" ? /^(-[rBRE]|--run|--process-(begin|code|end))$/
    : /^-[a-z]*e[a-z]*$/i; // perl -e/-ne/-E, ruby -e

/** The arguments of an interpreter that hold code: its options (`-eCODE`, `--eval=CODE`), the code itself, and any
 *  further code option. What looks like the script may be the value of an option, so options after it count too. */
function codeOf(prog: string, args: readonly string[], own: { at: number; code: boolean }): string[] {
  const flag = prog.startsWith("python") ? /^-[a-z]*c[a-z]*$/i : codeFlagOf(prog); // python's -m names a module
  if (!own.code) return args.filter((a, i) => a.startsWith("-") || (i > 0 && flag.test(args[i - 1]!)));
  const texts = args.slice(0, own.at + 1);
  if (prog.startsWith("python")) return texts; // the rest belongs to the code
  for (let i = own.at + 1; i < args.length; i++) if (args[i]!.startsWith("-")) texts.push(args[i]!, flag.test(args[i]!) ? args[++i] ?? "" : "");
  return texts;
}

/** Does an interpreter invoked with `args` take its program from an argument (code, module or script file)
 *  rather than from stdin? `at` is the argument that names it, `code` says it is code rather than a file. Options
 *  that consume a value are skipped with it, so that value is not read as a script name (`bash -o pipefail`,
 *  `node -r ts-node/register`). */
function ownProgram(prog: string, args: readonly string[]): { found: boolean; at: number; code: boolean } {
  const shell = SHELL.test(prog);
  const python = prog.startsWith("python");
  const codeFlag = codeFlagOf(prog);
  const takesValue = shell ? /^[-+]o$/
    : python ? /^(-[WXQ]|--check-hash-based-pycs)$/
    : /^node(js)?$/.test(prog) ? /^(-[rC]|--(require|import|loader|experimental-loader|env-file|env-file-if-exists|input-type|title|conditions|stack-trace-limit|redirect-warnings))$/
    : prog === "bun" ? /^(-[rcdlF]|--(preload|require|import|cwd|config|define|loader|filter|port|conditions|title|user-agent|tsconfig-override|shell|env-file))$/
    : prog === "deno" ? /^(-[cL]|--(config|import-map|log-level|ext|cert|location|seed|lock|preload|import))$/
    : prog === "php" ? /^-[cdz]$/
    : prog === "ruby" ? /^-[IrC]$/
    : /^-[IrM]$/;
  // Code built at run time (a `$(...)` or backtick the outer shell expands) is as unknown as stdin.
  const evaluatesInput = shell ? /\$\(|`|\beval\b|\bsource\b|(^|\s)\.\s/ : /\$\(|`|\bexec\s*\(|\beval\b|\bnew\s+Function\b/;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    // The program is read from stdin.
    if (a === "-" || STDIN_FILE.test(a) || (shell && /^-[a-z]*s[a-z]*$/i.test(a))) return { found: false, at: i, code: false };
    if (python && /^-m[\w.]+$/.test(a)) return { found: true, at: i, code: false }; // -mjson.tool: a module, attached
    if (/^(bun|deno)$/.test(prog) && /^(run|repl)$/.test(a)) continue; // the program is still to come
    if (codeFlag.test(a)) {
      // -m names a module; -c/-e carry the code, which must not just run what arrived on stdin.
      if (python && /m/i.test(a) && !/c/i.test(a)) return { found: true, at: i, code: false };
      let at = i + 1;
      if (prog === "deno") while (args[at]?.startsWith("-")) at += takesValue.test(args[at]!) ? 2 : 1;
      const code = args[at] ?? "";
      return { found: code !== "" && !evaluatesInput.test(code), at, code: true };
    }
    if (takesValue.test(a)) { i++; continue; }
    if (!a.startsWith("-") && !a.startsWith("+")) return { found: true, at: i, code: false }; // a script file: stdin is its input
  }
  return { found: false, at: -1, code: false }; // a bare interpreter: stdin is the program
}

/** For the check of the text as written, which stays beside the word check (`resolveProgram` finds the program there).
 *  The program of the text as written: leading `VAR=val` and an `env`/`command`/`nice`/`time` wrapper are skipped.
 *  The real argv0 (basename, lowercased) and its token index, or null and -1 when there is none. */
function argv0At(tokens: string[]): { prog: string | null; at: number } {
  let i = 0;
  while (i < tokens.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(tokens[i]!)) i++; // VAR=val …
  // unwrap a thin launcher prefix (env FOO=bar prog … / command prog … / nice prog … / time prog …)
  while (i < tokens.length && WRAPPERS.has(baseName(tokens[i]!))) {
    i++;
    while (i < tokens.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(tokens[i]!) || /^-/.test(tokens[i]!))) i++;
  }
  return i < tokens.length ? { prog: baseName(tokens[i]!), at: i } : { prog: null, at: -1 };
}

// ── the graded risk ladder (ADR-0067): T0 read-only · T1 local-mutate · T2 reach-out · T3 destructive ──
const REACH_OUT = new Set(["curl", "wget", "nc", "ncat", "netcat", "scp", "sftp", "rsync", "telnet", "ftp"]);
const DESTRUCTIVE = new Set([
  "rm", "rmdir", "chmod", "chown", "chgrp", "kill", "killall", "pkill", "shred", "truncate", "ssh",
  // Windows delete verbs (cmd builtins + PowerShell cmdlet/alias). Windows shells are case-insensitive;
  // baseName() already lowercases argv0 and strips `.exe`, so DEL / Del / Remove-Item / remove-item all land
  // on these lowercase entries (issue #449, the "fix first" gap).
  "del", "erase", "rd", "remove-item", "ri",
]);
/** P-CTRL-REMOTE.1 (ADR-0531): a remote lane refuses KNOWN destructive programs outright but lets a human decide
 *  on an unknown one (also T3 here, fail-closed), so the two must be told apart. */
export const isDestructiveProgram = (prog: string): boolean => DESTRUCTIVE.has(prog);
const LOCAL_MUTATE = new Set(["mkdir", "touch", "ln", "cp", "mv", "tee", "patch"]);
/** The programs that read, or change local files, when they are used in their plain form. */
export const isRatedProgram = (prog: string): boolean =>
  SAFE_PROGRAMS.has(prog) || LOCAL_MUTATE.has(prog) || /^(git|sed|awk)$/.test(prog);
const PKG = /^(npm|pnpm|yarn|pip|pip3|pipx|apt|apt-get|yum|dnf|brew|gem|cargo|go|bundle|composer)$/;
const PKG_MUTATE = /\b(install|add|upgrade|update|i|get|remove|uninstall)\b/;

// P-OFFICE.1 (ADR-0306, decision 3): `officecli` (iOfficeAI/OfficeCLI) is an EXTERNAL binary, so it hits
// the unknown-program path and fail-closes EVERY call to T3 destructive. Right as a default, wrong in
// practice - reading a .docx must not weigh the same as `rm`. So the tier is keyed by SUBCOMMAND, the
// same shape GIT_READONLY uses for git: one lookup consulted from the classifier, not special cases
// sprinkled around it. A subcommand ABSENT from this table (unrecognized, or added by a future upstream
// release) deliberately falls through to the unknown-program path and keeps its fail-closed T3.
interface OfficeSub { tier: RiskTier; why: string }
const OFFICECLI_SUBS: Record<string, OfficeSub> = {
  // T0 - pure inspection. `view` (including `view html` / `view outline`) and `get` only READ a document
  // and print/emit structure, which is the read the ladder already calls T0 for `cat`.
  view: { tier: "T0", why: "read-only inspection (html/outline/text)" },
  get: { tier: "T0", why: "read-only element query" },
  // T1 - they WRITE document files, but only inside the workspace the agent was already given: exactly
  // the weight the ladder gives `cp` / `mv` / `sed` (LOCAL_MUTATE).
  create: { tier: "T1", why: "creates a document file in the workspace" },
  add: { tier: "T1", why: "writes elements into a workspace document" },
  set: { tier: "T1", why: "edits elements in a workspace document" },
  remove: { tier: "T1", why: "deletes elements from a workspace document" },
  close: { tier: "T1", why: "finalizes and closes a workspace document" },
  // T2, NOT T1 - both escape the workspace, which is what separates reach-out from local-mutate:
  //   `install` copies the binary onto PATH and injects skill files into detected agent config dirs,
  //   i.e. it mutates the MACHINE and other harnesses (ADR-0306 non-goals bar it from touching LUCID's
  //   own skill set at all, so it must never auto-run at the local-mutate dial);
  //   `watch` BINDS a localhost live-preview server (:26315) and keeps serving workspace files for as
  //   long as it runs - a listening socket is a network posture, not a one-shot file write (ADR-0305).
  install: { tier: "T2", why: "copies a binary onto PATH and writes agent config dirs outside the workspace" },
  watch: { tier: "T2", why: "binds a localhost live-preview server" },
};

// sed programs differ on a "/" inside [...], so an address that has one is not read.
const SED_ADDRESS = String.raw`(?:\d+(?:~\d+)?|\$|\/(?:[^\/\\\n[]|\\[^\n]|\[[^\/\]\n]+\])*\/[IM]*)`;
const SED_ADDRESSES = new RegExp(String.raw`^\s*(?:${SED_ADDRESS}(?:\s*,\s*(?:${SED_ADDRESS}|[+~]\d+))?)?\s*!?\s*`);

/** One plain `s` command with no flag that runs or writes, or p, d or q; either may have an address. */
function isPlainSed(text: string): boolean {
  if (text.includes("\n")) return false;
  const script = text.slice(SED_ADDRESSES.exec(text)?.[0].length ?? 0);
  if (/^[pdq]\s*$/.test(script)) return true;
  const delimiter = script[1];
  if (script[0] !== "s" || !delimiter || /[\\\w\s]/.test(delimiter)) return false;
  let seen = 0;
  let i = 2;
  for (; i < script.length && seen < 2; i++) {
    if (script[i] === "\\") i++;
    else if (script[i] === delimiter) seen++;
  }
  return seen === 2 && /^[gpiIM0-9]*$/.test(script.slice(i));
}

/** T1 when every script of a sed call is plain, else T3. `files`: the words that are not a script. */
function sedTier(args: readonly string[]): { tier: RiskTier; files: string[] } {
  const scripts: string[] = [];
  const operands: string[] = [];
  const copies: string[] = []; // where -i keeps the old text
  let bareInPlace = false;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (!a.startsWith("-") || a === "-") { operands.push(a); continue; }
    if (a.startsWith("--in-place=")) { copies.push(a.slice(11)); continue; }
    if (/^--(quiet|silent|regexp-extended|separate|unbuffered|null-data|posix|debug|sandbox|follow-symlinks|in-place|line-length=\d+)$/.test(a)) continue;
    const long = /^--expression(?:=(.*))?$/s.exec(a);
    if (long) { scripts.push(long[1] ?? args[++i] ?? ""); continue; }
    const short = /^-[nErsuz]*(?:(i)(.*)|e(.*))?$/s.exec(a);
    if (!short) return { tier: "T3", files: [] };
    if (short[1]) { bareInPlace ||= !short[2]; copies.push(short[2]!); }
    else if (short[3] !== undefined) scripts.push(short[3] || (args[++i] ?? ""));
  }
  if (!scripts.length && operands.length) {
    // `sed -i '' SCRIPT`: BSD reads the empty word as the suffix, so the script is the next one.
    if (bareInPlace && operands[0] === "" && operands.length > 1) operands.shift();
    scripts.push(operands.shift()!);
  }
  return { tier: scripts.length && scripts.every(isPlainSed) ? "T1" : "T3", files: [...operands, ...copies] };
}

/** Tier for a RISKY (non-catastrophic) single program. Fail-closed: an unknown program is T3. */
function riskyTier(prog: string, raw: string): RiskTier {
  if (REACH_OUT.has(prog)) return "T2";
  if (PKG.test(prog) && PKG_MUTATE.test(raw)) return "T2";
  if (DESTRUCTIVE.has(prog)) return "T3";
  if (LOCAL_MUTATE.has(prog)) return "T1";
  return "T3"; // unknown risky → fail-closed to destructive
}

/**
 * Classify a shell command into safe/risky + a graded tier + a pin key + the catastrophic flag. Pure,
 * fail-closed. A clean read-only corpus must produce NO risky verdicts; a dangerous corpus must be 100%
 * flagged; an unparseable/unknown command is T3 (ADR-0067). `shell` is the kind of shell that reads the command:
 * in a POSIX one an operator or a line break inside closed quotes is text, while cmd and PowerShell read quotes
 * another way, so there it always counts.
 */
export function classifyCommand(cmd: string, shell: "posix" | "windows" = process.platform === "win32" ? "windows" : "posix"): ExecClass {
  const raw = (cmd ?? "").trim();
  const risky = (tier: RiskTier, key: string | null, reason: string, programs: string[]): ExecClass =>
    ({ risk: "risky", tier, key, alwaysPrompt: tier === "T4", reason, programs });
  if (!raw) return risky("T3", null, "empty/unparseable command", []);
  const windows = shell === "windows";
  const first = argv0At([...tokenSpans(raw)].map((s) => s.text)).prog;
  const written = first && isName(first) ? first : null;

  // 0. A command too long to read always asks (T4).
  if (Buffer.byteLength(raw) > MAX_COMMAND) return risky("T4", null, WHY.size, written ? [written] : []);

  const line = readLine(raw);
  const words = line.cmds[0]?.words ?? [];
  const r = resolveProgram(words, windows);
  const programs = [...new Set([...(written ? [written] : []), ...programsOf(words, r)])];

  // 1. Catastrophic commands first: they win over everything, even inside a compound command, a program named by
  //    path or the command a launcher runs (#616). (T4) Dashes PowerShell accepts for "-" and cmd's escape
  //    character are read as cmd and PowerShell read them, in a second look.
  const ctx: Reading = { left: MAX_READ, seen: new Set() };
  const fatal = fatalIn(raw, false, 0, ctx, line) ?? fatalIn(raw.replace(/[\u2013-\u2015]/g, "-").replaceAll("^", ""), false, 0, ctx);
  if (fatal) return risky("T4", programs[0] ?? null, fatal, programs);

  // 2. Compound / write-capable (pipes, chaining, substitution, redirection) → risky, un-pinnable (T3). The reader says
  //    so, or an operator stands outside the quoted text.
  if (line.compound || COMPOUND.test(windows ? raw : withoutQuoted(raw, line))) return { ...risky("T3", null, "compound or redirecting command", programs), compound: true };
  if (windows && line.posix) return risky("T3", null, "a comment or an escape that this shell reads differently", programs);

  // 3. The program must be named plainly, and every word must be one a shell passes on as written.
  if (line.cmds[0] && isLookup(line.cmds[0])) return { risk: "safe", tier: "T0", key: "command", alwaysPrompt: false, reason: "looks up a program", programs };
  if (r.at < 0) return risky("T3", null, r.after < 0 ? "no resolvable program" : "runs its command through a wrapper with options", programs);
  if (!r.plain) return risky("T3", null, "sets a variable for the command, or names its program by path", programs);
  const word = words[r.at]!;
  const rest = words.slice(r.at + 1);
  const input = line.cmds[0]!.from;
  const prog = baseName(word.text);
  // A POSIX shell tells `Git` from `git`, so a rating for the one says nothing about the other. In a system folder both
  // are installed programs.
  if (!windows && /^[^\/]*[A-Z][^\/]*$/.test(word.text) && (isRatedProgram(prog) || riskyTier(prog, raw) !== "T3"))
    return risky("T3", null, "a program name in capitals", programs);
  const rule = OPTION_RULES.get(prog);
  const optionsMatter = prog === "git" || (rule && prog !== "printf");
  const mayBeOption = (w: Word): boolean => w.glob || (w.level === 2 && (w.varAt === 0 || w.text[0] === "-"));
  // A `"$NAME"` is one word of unknown text. It is fine where no option can write or run; else it must start with a
  // character that makes it an operand. A glob can turn into an option the same way.
  const unclear = line.unclosed || word.level > 1 || (/[*?[]/.test(word.text) && word.text !== "[")
    || [...rest, ...input, ...line.cmds[0]!.here].some((w) => w.level > 2)
    || input.some((w) => /^\/+dev\/+(tcp|udp)\//.test(w.text)) // bash opens a connection for these
    || (optionsMatter
      ? rest.some(mayBeOption)
      : prog === "printf" ? rest.length > 1 && mayBeOption(rest[0]!) // its -v is always its first word
      : !SAFE_PROGRAMS.has(prog) && prog !== "officecli" && rest.some((w) => w.level === 2));
  if (unclear) return risky("T3", null, "a word this policy cannot read (an expansion, an escape or a glob)", programs);
  const args = rest.map((w) => w.text);
  const rated = (tier: RiskTier, reason: string): ExecClass =>
    ({ risk: tier === "T0" ? "safe" : "risky", tier, key: prog, alwaysPrompt: false, reason, programs });

  // In double quotes a POSIX shell passes `\\` on as one backslash; the shells of Windows pass both.
  const quotedShare = windows && /"\\\\[^\s"]/.test(raw);
  const address = quotedShare || input.some((w) => opensAddress(w.text, windows));

  // 4. git: only the read-only forms are safe; push/pull/fetch/clone and an address reach out (T2), else local (T1).
  if (prog === "git") { const g = rateGit(args, address, windows); return rated(g.tier, g.why); }

  // 5. officecli (ADR-0306): tier by SUBCOMMAND via OFFICECLI_SUBS, so a read (`view`/`get`) is T0 like
  //    `cat` while a document write is T1 like `cp`. An unrecognized subcommand matches NOTHING here and
  //    falls through to step 7, keeping the fail-closed T3 default the unknown path already gives it.
  if (prog === "officecli") {
    const sub = rest.find((w) => !w.text.startsWith("-"));
    const hit = sub && sub.level < 2 && Object.hasOwn(OFFICECLI_SUBS, sub.text.toLowerCase()) ? OFFICECLI_SUBS[sub.text.toLowerCase()] : undefined;
    if (hit) return rated(hit.tier, `officecli ${sub!.text.toLowerCase()}: ${hit.why}`);
  }

  // 6. A safe program, unless an option makes it write or run something, or it opens an address (T2).
  if (SAFE_PROGRAMS.has(prog)) {
    const tier = rule?.(args, windows);
    if (tier === "T3") return rated(tier, `${prog} with a writing/executing flag`);
    if (!TEXT_PROGRAMS.has(prog)) {
      const pattern = patternWords(prog, args);
      // omp's own local addresses only read, unless an option writes.
      const opens = (a: string): boolean => opensAddress(a, windows) && !(!tier && OMP_READERS.has(prog) && OMP_LOCAL.test(a));
      if (quotedShare || input.some((w) => opens(w.text)) || args.some((a, i) => !pattern.has(i) && opens(a)))
        return rated("T2", `${prog} opens an address on another machine`);
    }
    if (tier) return rated(tier, `${prog} with a writing/executing flag`);
    // nohup keeps the output in a file when it has a terminal.
    return words.slice(0, r.at).some((w) => baseName(w.text) === "nohup") ? rated("T1", "nohup can write nohup.out") : rated("T0", `read-only ${prog}`);
  }
  if (prog === "sed") {
    const { tier, files } = sedTier(args);
    if (tier === "T3") return rated(tier, "sed with a script that can write files or start programs");
    return address || files.some((a) => opensAddress(a, windows)) ? rated("T2", "sed opens an address on another machine") : rated(tier, "sed edits text");
  }

  // 7. Everything else is risky (fail-closed) but pinnable by program.
  return rated(riskyTier(prog, raw), `${prog} is not a known read-only command`);
}

/** The names of the program a command starts, or of every word that may be it. */
function programsOf(words: readonly Word[], r: Resolved): string[] {
  if (r.at >= 0) return [baseName(words[r.at]!.text)];
  return r.after < 0 ? [] : words.slice(r.after).map((w) => w.text).filter((t) => !/^-|=/.test(t)).map(baseName).filter(isName);
}

/** Can `word` be the name of a program? Not a number (the 10 of `nice -n 10`), nor one with an operator in it. */
const isName = (word: string): boolean => !/^\d*$|[;|&<>()]/.test(word);

/** `command -v NAME` and `command -V NAME` only say where a program is. With a redirect the command is rated like any
 *  other that has it. */
const isLookup = ({ words, into, from, here, doc }: Cmd): boolean =>
  words.length > 2 && !into.length && !from.length && !here.length && !doc
  && words[0]!.text === "command" && /^-[vV]$/.test(words[1]!.text)
  && words.slice(1).every((w, i) => w.level === 0 && (i === 0 || /^\w[\w.+-]*$/.test(w.text)));

/** `raw` with its closed quoted texts and escaped characters taken out. Only for a line that is not compound. */
function withoutQuoted(raw: string, line: Line): string {
  const parts: string[] = [];
  let from = 0;
  for (const [start, end] of line.quoted) { parts.push(raw.slice(from, start)); from = end; }
  return parts.join("_") + "_" + raw.slice(from);
}

/** The tokens of `cmd` from `from` on, split at whitespace and honoring simple quotes, with the offset just past each. */
function* tokenSpans(cmd: string, from = 0): Generator<{ text: string; end: number }> {
  const re = /"([^"]*)"|'([^']*)'|(\S+)/g;
  re.lastIndex = from;
  let m: RegExpExecArray | null;
  while ((m = re.exec(cmd))) yield { text: m[1] ?? m[2] ?? m[3] ?? "", end: re.lastIndex };
}

/** The program name of code that may start any program. For the managed denylist it stands for every program. */
export const UNKNOWN_PROGRAM = "unknown";

/** The `eval` tool runs arbitrary code, and that code can run shell commands without an ask of their own. Always
 *  risky, T3, pinnable by "eval" (so danger-mode / an explicit allow-program can still silence it). T4 when the code
 *  holds a catastrophic command, also inside a string, or is too long to read (ADR-0841). */
export function classifyEval(code = ""): ExecClass {
  const fatal = Buffer.byteLength(code) > MAX_COMMAND ? WHY.size : fatalInCode(code, 0, { left: MAX_READ, seen: new Set() });
  return {
    risk: "risky", tier: fatal ? "T4" : "T3", key: "eval", alwaysPrompt: fatal !== null,
    reason: fatal ? `eval holds a command that always asks: ${fatal}` : "eval executes arbitrary code", programs: ["eval", UNKNOWN_PROGRAM],
  };
}

/** Why code in a programming language is catastrophic, or null: it holds one of those commands, as it stands, as a list
 *  of words, or in a string. */
function fatalInCode(code: string, depth: number, ctx: Reading): string | null {
  ctx.left -= code.length + 16;
  if (depth > MAX_DEPTH || ctx.left < 0) return WHY.nested;
  // The whole text with the marks around strings and lists taken out, so `["rm", "-rf", "x"]` reads as a command.
  // A "|" between two names is an operator here, so a pipe counts only inside a string.
  const flat = fatalWords(code) ?? fatalWords(code.replace(/\\[nrt]|["'`()[\]{},\\]/g, " "));
  if (flat) return flat;
  // Then each string as a command line of its own. A quote with no partner (an apostrophe in a comment) starts none:
  // a single or double quote closes on its own line, unless it is tripled.
  const none = new Map<string, number>(); // up to where a kind of quote is known to have no partner
  // Strings with only commas, opening brackets and names between them are also the words of one command
  // (`["rm", "--recursive"]`, `spawn("rm", ["--recursive"])`).
  let list: string[] = [];
  let after = 0;
  const listed = (): string | null => list.length < 2 ? null : fatalCommand({
    words: list.map((text) => ({ text, level: 0, varAt: -1, quotedAt: 0, glob: false, sub: false, from: 0, to: 0, proc: false })),
    piped: false, group: false, into: [], from: [], here: [], doc: "",
  }, [], depth, ctx);
  for (let i = 0; i < code.length; i++) {
    const quote = code[i]!;
    if (quote !== '"' && quote !== "'" && quote !== "`") continue;
    const start = i;
    const triple = quote !== "`" && code.startsWith(quote.repeat(3), i);
    if (triple) i += 2;
    const mark = triple ? quote.repeat(3) : quote;
    if (i < (none.get(mark) ?? 0)) continue;
    const lines = triple || quote === "`";
    let end = i + 1;
    while (end < code.length && !code.startsWith(mark, end) && (lines || code[end] !== "\n")) end += code[end] === "\\" ? 2 : 1;
    if (!code.startsWith(mark, end)) { none.set(mark, end); continue; }
    const text = code.slice(i + 1, end).replace(/\\([^])/g, (_, c: string) => (c === "n" || c === "r" ? "\n" : c === "t" ? " " : c));
    const joins = /^[\s,[(\w.]*$/.test(code.slice(after, start));
    const hit = (joins ? null : listed()) ?? fatalIn(text, false, depth, ctx);
    if (hit) return hit;
    if (joins) list.push(text); else list = [text];
    after = end + mark.length;
    i = after - 1;
  }
  return listed();
}

// ── the unattended loop dial (ADR-0067) ──────────────────────────────────────────────────────────────
// The /goal loop runs with no human to prompt, so risk awareness becomes a STANDING posture: a per-
// command-TYPE ceiling. A command auto-runs in the loop IFF its classified tier ≤ that type's dial AND
// it isn't catastrophic (T4 runs at a T4 dial only). A row the user did not set stands at DIAL_DEFAULT (goal_dial.ts).

/** Command/tool TYPES the dial matrix exposes (the normalizeToolName classes that can mutate/reach out).
 *  read + search are fixed T0 (no dial row). */
export type DialType = DialRow;
export const DIAL_TYPES: DialType[] = ["shell", "edit", "delete", "web-fetch", "web-search", "subagent"];
export type LoopDial = Partial<Record<DialType, RiskTier>>;

/** Pure loop decision: may a command of `tier` auto-run under a dial set to `dialMax`? Auto iff tier ≤ dialMax,
 *  so T4 (catastrophic) runs only under a T4 "full auto" dial. An absent dial defaults to T0 (the safest,
 *  most-blocking posture). */
export function loopVerdict(dialMax: RiskTier | undefined, tier: RiskTier): "auto" | "block" {
  const ceil = dialMax ?? "T0";
  // P-AUTO.FULL1 (ADR-0639): a dial at T4 ("full auto") auto-runs everything, the catastrophic tier included;
  // below it T4 still blocks. The managed loop ceiling clamps the dial first (clampDialRow), so an org that caps
  // loops below T4 keeps the block.
  if (tier === "T4" && ceil !== "T4") return "block";
  return TIER_ORDER[tier] <= TIER_ORDER[ceil] ? "auto" : "block";
}

/** Tighten one dial row by the managed loop ceiling (ADR-0068) — never higher than the org's max. */
export function clampDialRow(row: RiskTier | undefined, managedMax?: RiskTier): RiskTier {
  const r = row ?? "T0";
  if (managedMax === undefined) return r;
  if (!isRiskTier(managedMax)) return "T0";
  return TIER_ORDER[r] > TIER_ORDER[managedMax] ? managedMax : r;
}

/** Is this program on the managed denylist? The entry "*" stands for every program, also one without a name (a compound command). */
export function denies(store: ExecStore, key: string | null): boolean {
  return (store.denyPrograms ?? []).some((p) => p === EVERY_PROGRAM || p === key);
}

// ── pure verdict + choice-folding (mirrors egress) ───────────────────────────────────────────────────

/** The program of `cls` that the organization's managed policy denies, or null. Under the entry "*" every command has
 *  one, also a command whose program has no name. */
export function deniedProgram(store: ExecStore, cls: ExecClass): string | null {
  if (denies(store, null)) return cls.key ?? cls.programs[0] ?? "this command";
  return cls.programs.find((p) => denies(store, p)) ?? null;
}

/**
 * Pure decision for a classified call. `unattended` (a /goal loop with no human) BLOCKS where an
 * interactive session would PROMPT. `turnAllowed` is the in-memory allow-turn scope (interactive only —
 * the backend never sets it unattended). Fail-closed throughout.
 */
export function execVerdict(
  store: ExecStore,
  cls: ExecClass,
  opts: { unattended?: boolean; turnAllowed?: boolean } = {},
): ExecVerdict {
  const gate: ExecVerdict = opts.unattended ? "block" : "prompt";
  if (denies(store, null)) return gate; // every program is denied, read-only ones too
  if (cls.risk === "safe") return "allow";
  // A managed denylisted program can never be auto-allowed (overrides danger + pins, like an egress deny).
  if (deniedProgram(store, cls)) return gate;
  // P-AUTO.FULL1 (ADR-0639): danger mode is FULL auto: it runs the catastrophic patterns too (sudo, ssh into
  // sudo, rm -rf, pipe-to-shell), attended or not. Only the organization's managed policy still stops it: a
  // denylisted program (above) or `disableDangerMode` (clampExec turns danger off).
  if (store.dangerMode) return "allow";
  // Catastrophic: never silenced by the narrower standing scopes (this turn, an allowed program).
  if (cls.alwaysPrompt) return gate;
  if (opts.turnAllowed) return "allow";
  if (cls.key && (store.allowPrograms ?? []).includes(cls.key)) return "allow";
  return gate;
}

/** What allowing any call of the debugger for the turn adds: the rest of its session, in any folder, for the agent that asked. */
const DEBUGGER_SCOPE = "debugger";
const debugScope = (agent = "main"): string => `${DEBUGGER_SCOPE} ${agent}`;
/** What "allow for the rest of this turn" covers for an ask: its program, or the command itself when no program stands
 *  for it, or every command (`EVERY_COMMAND`) for a compound one. */
const EVERY_COMMAND = "every command";
const turnScope = (cls: ExecClass, command: string): string =>
  cls.key ? `program ${cls.key}` : cls.compound ? EVERY_COMMAND : `command ${command}`;
/** The folder a call names to run in. The same command does something else in another folder, so an answer for the
 *  turn holds in its own only. */
const folderOf = (toolCall: unknown): string => {
  const { cwd } = record(record(toolCall).rawInput ?? record(toolCall).input);
  return JSON.stringify(cwd ?? null);
};
/** The answers "allow for the rest of this turn" of one turn, each `<folder> <scope>`. */
export const allowForTurn = (turn: Set<string>, toolCall: unknown, cls: ExecClass, command: string, agent?: string): void => {
  if (cls.debug !== "session") turn.add(`${folderOf(toolCall)} ${turnScope(cls, command)}`);
  if (cls.debug) turn.add(debugScope(agent));
};
export const allowedForTurn = (turn: ReadonlySet<string>, toolCall: unknown, cls: ExecClass, command: string, agent?: string): boolean =>
  (cls.debug === "session" && turn.has(debugScope(agent))) || [EVERY_COMMAND, turnScope(cls, command)].some((scope) => turn.has(`${folderOf(toolCall)} ${scope}`));
/** What was allowed of the debugger's session ends, for every agent. */
export const debuggerEnds = (turn: Set<string>): void => { for (const scope of turn) if (scope.startsWith(DEBUGGER_SCOPE)) turn.delete(scope); };
/** Text a debugger runs as a program: its `shell`, `!`, `|`, `pipe`, `platform shell`, `python` and other commands that
 *  run one or start the debuggee again, and a call that starts one from inside it. Over-asks for a variable so named. */
const DEBUGGER_RUNS = /(?:^|[\s;(])(?:[!|](?!=)|(?:she\w*|pip\w*|py\w*|pi|make|guile|gu|platform|script|source|eval|interpreter-exec|run|r|start\w*)(?![\w.\[\]]))|\$_\w*shell\w*|\b(?:system|popen|exec[lv]\w*|posix_spawn\w*|spawn\w*|subprocess|__import__|child_process)\b/i;
/** Whether a call in a debugger's session may start a program: it is then asked about, whatever was allowed of the
 *  session. A request of the adapter's own can do anything. */
const debuggerStarts = (input: Record<string, unknown>): boolean =>
  String(input.action).toLowerCase() === "custom_request"
  || [input.expression, input.condition, input.hit_condition].some((v) => typeof v === "string" && DEBUGGER_RUNS.test(v));

/** P-EXEC.1 (ADR-0066): the exec tools omp is told to PROMPT for, by name. A `command` string in the call's
 *  rawInput is the stronger signal (execCommand). */
export const EXEC_TOOLS = /\b(bash|eval|shell|execute|terminal)\b/;

const record = (v: unknown): Record<string, unknown> => (v && typeof v === "object" ? (v as Record<string, unknown>) : {});

/** The lowercased names a permission ask goes by: the tool call's kind, title and name, plus the request-level tool
 *  names some agents send beside it (`{ tool: "bash", toolCall: {...} }`). */
export function askToolName(toolCall: unknown, ...requestTools: unknown[]): string {
  const tc = record(toolCall);
  return [tc.kind, tc.title, tc.name, tc.toolName, ...requestTools].filter((v) => typeof v === "string" && v).join(" ").toLowerCase();
}

/** Pull the command/code an exec tool call will run, from its rawInput. `command`/`cmd`/`script` always name a
 *  command; `code`/`source`/`input` do only on an exec tool (#616: an edit or apply-patch carries its patch in
 *  `input`, which is text, not a command). */
export function execCommand(toolCall: unknown, toolName: string = askToolName(toolCall)): string | null {
  const tc = record(toolCall);
  const ri = record(tc.rawInput ?? tc.input);
  const keys = EXEC_TOOLS.test(toolName) ? ["command", "cmd", "script", "code", "source", "input"] : ["command", "cmd", "script"];
  for (const k of keys) {
    const v = ri[k];
    if (typeof v === "string" && v.trim()) return v.trim();
  }
  return null;
}

/** #612: the floor a lane's session grant does not cross (Fleet FULL auto-mode keeps only its managed-deny part since
 *  P-FLEET.AUTO2, ADR-0611: execManagedDeny). It is the floor execVerdict keeps under allow-turn: a catastrophic
 *  command (ALWAYS_PROMPT) or a managed-denylisted program. Returns why the ask must reach a human, or null when
 *  it is not an exec ask or may run unasked. `requestTools` are the request-level tool names (#616). Pure apart
 *  from `store`. */
export function execFloor(toolCall: unknown, store: ExecStore, ...requestTools: unknown[]): string | null {
  const cls = classifyExecAsk(toolCall, askToolName(toolCall, ...requestTools))?.cls;
  if (!cls) return null;
  return execVerdict({ ...store, dangerMode: false }, cls, { turnAllowed: true }) === "allow" ? null : cls.reason;
}

/** P-FLEET.AUTO2 (ADR-0611): the part of the floor Fleet FULL auto-mode still keeps: a program the organization's
 *  managed policy denies (`denyPrograms`, ADR-0068). The user's own switch never widens what the org forbids.
 *  Catastrophic patterns are the user's call in auto-mode; a session grant keeps the whole floor (execFloor). */
export function execManagedDeny(toolCall: unknown, store: ExecStore, ...requestTools: unknown[]): string | null {
  const cls = classifyExecAsk(toolCall, askToolName(toolCall, ...requestTools))?.cls;
  const denied = cls && deniedProgram(store, cls);
  return denied ? `${denied} is denied by your organization's policy` : null;
}

const textsIn = (input: Record<string, unknown>, keys: readonly string[]): string | null =>
  [...new Set(keys.map((k) => input[k]).filter((v): v is string => typeof v === "string" && v.trim() !== "").map((v) => v.trim()))].join("\n") || null;

/** The tools of omp that start a program without being given a command (web_targets.ts isRuled), and what they start;
 *  `UNKNOWN_PROGRAM` when the call does not say. */
const STARTS: Readonly<Record<string, string>> = { debug: UNKNOWN_PROGRAM, lsp: UNKNOWN_PROGRAM, security_scan: UNKNOWN_PROGRAM, github: "gh", gitlab: "glab" };
const quoted = (word: string): string => (/^[\w./:=@%+,-]+$/.test(word) ? word : `'${word.replaceAll("'", "'\\''")}'`);

/** A call of one of them. It always asks, unless every command is allowed: no program's name stands for what it does.
 *  A program for a debugger is also rated as the command it is, so what no standing answer covers there is not covered here. */
function classifyStart(tool: string, input: Record<string, unknown>): { cls: ExecClass; shown: string } {
  const args = Array.isArray(input.args) ? input.args.map(String) : [];
  const command = typeof input.program === "string" && input.program.trim() ? [input.program, ...args].map(quoted).join(" ") : null;
  const rest = Object.entries(input).filter(([k]) => command === null || (k !== "program" && k !== "args"));
  const listed = rest.map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
  const shown = [...(command === null ? [] : [command]), `tool: ${tool}`, ...listed].join("\n");
  const inner = command === null ? null : classifyCommand(command);
  const fatal = Buffer.byteLength(shown) > MAX_COMMAND ? WHY.size : inner?.alwaysPrompt ? inner.reason : command === null ? fatalInCode(shown, 0, { left: MAX_READ, seen: new Set() }) : null;
  return {
    cls: {
      risk: "risky", tier: fatal ? "T4" : "T3", key: null, alwaysPrompt: fatal !== null,
      reason: fatal ?? (command === null ? `${tool} can start a program` : `${tool} starts a program`),
      programs: [...new Set([tool, ...(inner?.programs ?? []), STARTS[tool]!])],
      ...(tool !== "debug" ? {} : /^(launch|attach)$/i.test(String(input.action)) ? { debug: "start" as const } : debuggerStarts(input) ? {} : { debug: "session" as const }),
    },
    shown,
  };
}

/** The class of an exec permission ask and the text to show for it, or null when the ask is not an exec ask. A
 *  `command`, `cmd` or `script` string is always rated as a command (ADR-0841): the tool name holds the title, which the
 *  agent writes, so it picks the eval class only for an ask that carries code. Different commands in one ask are rated as
 *  the lines of one. Code beside a command: the stricter tier, and no standing allow covers the pair. */
export function classifyExecAsk(toolCall: unknown, toolName: string): { cls: ExecClass; shown: string } | null {
  const tc = record(toolCall);
  const input = record(tc.rawInput ?? tc.input);
  const starts = [tc.kind, tc.name, tc.toolName].find((t): t is string => typeof t === "string" && Object.hasOwn(STARTS, t));
  if (starts && isRuled(starts, input)) return classifyStart(starts, input);
  const command = textsIn(input, ["command", "cmd", "script"]);
  if (/\beval\b/.test(toolName)) {
    const code = textsIn(input, ["code", "source", "input"]);
    if (command === null) {
      // Code in a field this file does not know is read, and shown, with the whole input.
      const shown = code ?? (Object.keys(input).length ? JSON.stringify(input) : null);
      return { cls: classifyEval(shown ?? toolName), shown: shown ?? "eval" };
    }
    if (code !== null) {
      const a = classifyCommand(command), b = classifyEval(code);
      const cls = TIER_ORDER[a.tier] > TIER_ORDER[b.tier] ? a : b;
      return { cls: { ...cls, key: null, compound: true, programs: [...new Set([...a.programs, ...b.programs])] }, shown: `${command}\n${code}` };
    }
  }
  const shown = command ?? execCommand(toolCall, toolName) ?? (EXEC_TOOLS.test(toolName) ? toolName : null);
  return shown === null ? null : { cls: classifyCommand(shown), shown };
}

/** P-FLEET.L15 (ADR-0338): the ACP response to omp's form elicitation.
 *  `decline` is the fail-closed default: omp reads anything that is not an explicit accept as a denial, and so is a
 *  reply of another shape (a bare `{ value }`, `{}`), with no prompt shown anywhere. Who may approve: tool_approval.ts. */
export interface ElicitationAnswer { action: "accept" | "decline"; content?: { value: string } }

/** The option strings omp offered, read from the ONE place it actually puts them.
 *
 *  This function exists because a second implementation guessed wrong and denied every tool call in a fleet
 *  lane for as long as it shipped. omp sends a JSON-Schema form, so the choices live at
 *  `requestedSchema.properties.value.enum` as an array of STRINGS. They are NOT at `params.options` (that is
 *  the shape of the OUTER `session/request_permission` request, which is a different message with a
 *  different schema) and not at `params.schema.options` (that shape does not exist anywhere). Reading either
 *  of those yields `[]`, which silently becomes a decline. */
export function elicitationOptions(params: unknown): string[] {
  if (!params || typeof params !== "object" || !("requestedSchema" in params)) return [];
  const schema = params.requestedSchema;
  if (!schema || typeof schema !== "object" || !("properties" in schema)) return [];
  const props = schema.properties;
  if (!props || typeof props !== "object" || !("value" in props)) return [];
  const value = props.value;
  if (!value || typeof value !== "object" || !("enum" in value)) return [];
  const list = value.enum;
  return Array.isArray(list) ? list.filter((v): v is string => typeof v === "string") : [];
}

/** Pure update: fold a user's choice into the store. Returns a NEW store (never mutates). allow-once /
 *  allow-turn / deny persist nothing (turn scope is in-memory on the backend). */
export function applyExecChoice(store: ExecStore, cls: ExecClass, choice: ExecChoice): ExecStore {
  const allow = new Set(store.allowPrograms ?? []);
  let danger = store.dangerMode ?? false;
  switch (choice) {
    // Don't pin a catastrophic program (it always prompts anyway) or an un-pinnable compound (key=null).
    case "allow-program": if (cls.key && !cls.alwaysPrompt) allow.add(cls.key); break;
    case "danger": danger = true; break;
    case "allow-once": case "allow-turn": case "deny": break; // no persistence
  }
  return { dangerMode: danger, allowPrograms: [...allow], denyPrograms: store.denyPrograms };
}

/** ADR-0068 (P-ENT.1): tighten the user's exec store by the managed CEILING — never riskier than theirs.
 *  `denylist` programs are dropped from allow + pinned to always-prompt; `disableDangerMode` forbids
 *  allow-all. Pure, tighten-only. (The `maxAutoTier` ceiling governs the unattended loop — ADR-0067.) */
export function clampExec(store: ExecStore, managed?: ManagedExecPolicy): ExecStore {
  if (!managed) return store;
  const norm = (p: string) => p.trim().toLowerCase();
  const denied = new Set((policyList(managed.denylist, [EVERY_PROGRAM]) ?? []).map(norm).filter(Boolean));
  const allow = (store.allowPrograms ?? []).map(norm).filter((p) => !denied.has(p));
  const deny = new Set([...(store.denyPrograms ?? []).map(norm), ...denied]);
  const danger = managed.disableDangerMode ? false : store.dangerMode ?? false;
  return { dangerMode: danger, allowPrograms: [...new Set(allow)], denyPrograms: [...deny] };
}

// ── thin persistence (machine-level, like settings + egress) ─────────────────────────────────────────
/** The store as it is meant: a list that is none (`"touch"` holds "touch" for `includes`) allows nothing. */
function readExec(raw: unknown): ExecStore {
  const { dangerMode, allowPrograms = [], denyPrograms = [] } = record(raw);
  const names = (v: unknown): v is string[] => Array.isArray(v) && v.every((n) => typeof n === "string");
  return names(allowPrograms) && names(denyPrograms) ? { dangerMode: dangerMode === true, allowPrograms, denyPrograms } : {};
}
export function loadExec(): ExecStore {
  try { return existsSync(FILE) ? readExec(JSON.parse(readFileSync(FILE, "utf8"))) : {}; } catch { return {}; }
}

/** Read-side: the live (managed-clamped) exec store. */
export function execStore(): ExecStore {
  return clampExec(loadExec(), managedPolicyNow().config?.security?.exec);
}
/** Write-side: persist the user's choice (allow-once/allow-turn/deny are no-ops on disk). The file is loaded and saved
 *  under the policy lock; over one that cannot be read, its old text is kept beside it. Throws when the choice was not
 *  saved: the caller then denies the request. */
export function recordExec(cls: ExecClass, choice: ExecChoice): void {
  if (choice !== "allow-program" && choice !== "danger") return;
  changePolicy(FILE, () => {
    const raw = readStoreFile(FILE);
    const unreadable = raw === null || !!raw && ![raw.allowPrograms ?? [], raw.denyPrograms ?? []].every(Array.isArray);
    const store: ExecStore = unreadable ? {} : raw ?? {};
    writeStoreFile(FILE, { ...applyExecChoice(store, cls, choice), unreadable });
  });
}
