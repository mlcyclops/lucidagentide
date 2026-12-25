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
// Fail-closed: anything unparseable / compound-ambiguous / simply unknown is classified RISKY; a
// catastrophic ALWAYS_PROMPT set (sudo, rm -rf, pipe-to-shell, dd/mkfs, fork bomb, git reset --hard /
// clean -f / push --force) prompts despite a standing program allow or this-turn scope. Full auto (danger mode;
// a T4 loop dial; Fleet full auto-mode) runs it too: P-AUTO.FULL1 (ADR-0639). Only managed policy stops full auto.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { EVERY_PROGRAM, isRiskTier, managedConfig, type ManagedExecPolicy, policyList, type RiskTier, TIER_ORDER } from "./managed_config.ts";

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
}

// ── the classifier (the over-tested keystone, like the scanner) ──────────────────────────────────────

// Read-only programs that auto-approve when invoked WITHOUT a dangerous flag and WITHOUT shell control
// operators. Conservative on purpose — an unknown program is risky, not safe.
const SAFE_PROGRAMS = new Set([
  "ls", "cat", "head", "tail", "grep", "egrep", "fgrep", "rg", "ag", "pwd", "echo", "printf",
  "wc", "which", "type", "file", "stat", "true", "false", "dirname", "basename", "realpath",
  "readlink", "date", "whoami", "id", "uname", "hostname", "df", "du", "tree", "env", "find", "sort",
]);

// Programs that are read-only by default but DESTRUCTIVE under a flag → forced risky if the flag appears.
const DANGEROUS_FLAGS: Record<string, RegExp> = {
  find: /(^|\s)-(delete|exec|execdir|ok|okdir|fprint|fprintf|fls)\b/,
  sort: /(^|\s)(-o|--output)\b/,
};

// Read-only `git` subcommands (everything else under git → risky; catastrophic forms are ALWAYS_PROMPT).
const GIT_READONLY = new Set([
  "status", "diff", "log", "show", "branch", "rev-parse", "ls-files", "describe", "blame",
  "cat-file", "remote", "config", "shortlog", "reflog", "tag", "stash", "fetch",
]);

// Shell control operators that make a command compound / write-capable → risky and un-pinnable (key=null).
// A line break separates commands too, so a multi-line command is rated like any other compound command.
const COMPOUND = /[|;&\n\r]|&&|\|\||\$\(|`|>>|>|<\(/;

// Catastrophic patterns (T4). Each prompts (interactive) / blocks (unattended) despite a standing program allow
// or this-turn scope; only full auto runs them unasked (ADR-0639), and managed policy can still deny them.
/** `benign` (P-FLEET.AUTO1, ADR-0610) clears a match the pattern alone cannot tell apart from the danger it names. */
interface Catastrophic { re: RegExp; why: string; benign?: (cmd: string) => boolean }
const ALWAYS_PROMPT: Catastrophic[] = [
  { re: /(^|\s)(sudo|doas)\b/i, why: "runs as root (sudo/doas)" },
  { re: /(^|\s)rm\b(?=[^|;&]*\s-)[^|;&]*\b(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|(?=[^|;&]*\s-[a-z]*r)(?=[^|;&]*\s-[a-z]*f))/i, why: "recursive force-delete (rm -rf)" },
  { re: /\|\s*(?:sudo\s+)?(?:sh|bash|zsh|dash|ksh|python[0-9.]*|node|perl|ruby)\b/i, why: "pipes downloaded code into an interpreter", benign: (cmd) => pipesOnlyData(cmd) },
  { re: /(^|\s)dd\b/i, why: "raw disk write (dd)" },
  { re: /(^|\s)mkfs\b/i, why: "formats a filesystem (mkfs)" },
  { re: /:\s*\(\s*\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:/, why: "fork bomb" },
  { re: /(^|\s)git\b[^|;&]*\breset\b[^|;&]*--hard/i, why: "git reset --hard (discards work)" },
  { re: /(^|\s)git\b[^|;&]*\bclean\b[^|;&]*\s-[a-z]*f/i, why: "git clean -f (deletes untracked files)" },
  { re: /(^|\s)git\b[^|;&]*\bpush\b[^|;&]*(?:--force(?:-with-lease)?|\s-f\b)/i, why: "git push --force (rewrites remote history)" },
  // #616: the Windows forms. cmd's recursive switches, PowerShell's -Recurse (any abbreviation on Remove-Item and
  // `ri`; at least `-rec` on the aliases rm/rmdir/rd/del/erase, so POSIX `rm -r` keeps its tier), drive formats.
  { re: /(^|\s)(del|erase)\b[^|;&]*\s\/s\b/i, why: "recursive delete (del /s)" },
  { re: /(^|\s)(rd|rmdir)\b[^|;&]*\s\/s\b/i, why: "recursive directory delete (rd /s)" },
  { re: /(^|\s)(remove-item|ri)\b[^|;&]*\s-r[a-z]*\b/i, why: "recursive delete (Remove-Item -Recurse)" },
  { re: /(^|\s)(rm|rmdir|rd|del|erase)\b[^|;&]*\s-rec[a-z]*\b/i, why: "recursive delete (Remove-Item -Recurse)" },
  { re: /(^|\s)format(\.com)?\s+[a-z]:/i, why: "formats a drive (format)" },
  { re: /(^|\s)(format-volume|clear-disk)\b/i, why: "formats or wipes a disk" },
];

/** The launchers whose argument is itself a command (#616): a shell's `-c`, cmd's `/c` or `/k`, PowerShell's
 *  `-Command` (any abbreviation) or `-EncodedCommand`. Returns the command they would run, or null. */
function launcherPayload(prog: string, rest: string[]): string | null {
  if (/^(sh|bash|zsh|dash|ksh|fish)$/.test(prog)) {
    const i = rest.findIndex((t) => /^-[a-z]*c[a-z]*$/i.test(t));
    return i >= 0 && i + 1 < rest.length ? rest[i + 1]! : null;
  }
  if (prog === "cmd") {
    const i = rest.findIndex((t) => /^\/[ck]$/i.test(t));
    return i >= 0 ? rest.slice(i + 1).join(" ") : null;
  }
  if (prog === "powershell" || prog === "pwsh") {
    const enc = rest.findIndex((t) => /^-e(c|n(c(o(d(e(d(c(o(m(m(a(n(d)?)?)?)?)?)?)?)?)?)?)?)?)?$/i.test(t));
    // -EncodedCommand is base64 of UTF-16LE text: read the command it carries.
    if (enc >= 0) return Buffer.from(rest[enc + 1] ?? "", "base64").toString("utf16le");
    // -Command, or the arguments themselves when no -File names a script (5.1 runs them as a command).
    return rest.join(" ");
  }
  return null;
}

/** The catastrophic pattern `raw` matches (#616): the raw text first, then each command segment with its program
 *  resolved to a bare name (`/bin/rm`, `env X=1 rm`), then the command a launcher (`bash -c`, `cmd /c`,
 *  `powershell -Command`) would run. Only the program position is rewritten, so a quoted argument
 *  (`grep "rm -rf" log`) is not read as a command. */
function catastrophicIn(raw: string, depth = 0): Catastrophic | null {
  const hit = (c: Catastrophic, s: string): boolean => c.re.test(s) && !c.benign?.(s);
  for (const c of ALWAYS_PROMPT) if (hit(c, raw)) return c;
  if (depth > 4) return null;
  for (const seg of raw.split(/\|\||&&|[;&|\r\n]/)) {
    const spans = tokenSpans(seg);
    const { prog, at } = argv0At(spans.map((s) => s.text));
    if (!prog || at < 0) continue;
    const norm = `${prog}${seg.slice(spans[at]!.end)}`;
    for (const c of ALWAYS_PROMPT) if (hit(c, norm)) return c;
    const payload = launcherPayload(prog, spans.slice(at + 1).map((s) => s.text));
    if (payload !== null) {
      const hit = catastrophicIn(payload, depth + 1);
      if (hit) return hit;
    }
  }
  return null;
}

/** Every pipe into an interpreter in `cmd`: the interpreter's name and its argument tokens up to the next
 *  pipeline or list operator. Quote-aware, so `python -c "import a; b()"` keeps its code as one token. */
const PIPE_INTO_INTERPRETER = /\|\s*(?:sudo\s+)?(sh|bash|zsh|dash|ksh|python[0-9.]*|node|perl|ruby)\b/gi;

/** P-FLEET.AUTO1 (ADR-0610): true when every pipe into an interpreter in `cmd` hands it its program some
 *  other way (`-c` / `-e` code, `-m` module, a script file), so what arrives on stdin is DATA. The pattern
 *  exists for `curl … | sh`, where stdin IS the program; it also caught `curl … | python -c "parse it"`, the
 *  most common way an agent reads a JSON or HTML answer, and in Fleet full auto-mode every such call stopped
 *  for a human. Fail-closed: a bare interpreter, `-` or `-s` (read the program from stdin), or code that
 *  evaluates its input (`exec(`/`eval`, a shell `$(...)` or backtick) still counts as the catastrophic form. */
function pipesOnlyData(cmd: string): boolean {
  for (const m of cmd.matchAll(PIPE_INTO_INTERPRETER)) {
    const words: string[] = [];
    for (const s of tokenSpans(cmd.slice(m.index + m[0].length))) {
      if (/^(\||\|\||&&|;|&)$/.test(s.text)) break;
      // A paired quote is already gone from s.text, so a trailing one closes the string this pipe sits in
      // (`bash -lc 'curl x | sh'`): the interpreter's arguments end there, and a lone quote is no script name.
      const word = s.text.replace(/\\?["'`)]+$/, "");
      if (word) words.push(word);
      if (word !== s.text || /[;|&]$/.test(s.text)) break;
    }
    if (!interpreterHasOwnProgram(m[1]!.toLowerCase(), words)) return false;
  }
  return true;
}

/** Does an interpreter invoked with `args` take its program from an argument (code, module or script file)
 *  rather than from stdin? Options that consume a value are skipped with it, so that value is not read as a
 *  script name (`bash -o pipefail`, `node -r ts-node/register`). */
function interpreterHasOwnProgram(prog: string, args: readonly string[]): boolean {
  const shell = /^(sh|bash|zsh|dash|ksh)$/.test(prog);
  const python = prog.startsWith("python");
  const codeFlag = shell ? /^-[a-z]*c[a-z]*$/i
    : python ? /^-[a-z]*[cm][a-z]*$/i
    : prog === "node" ? /^(-[a-z]*[ep][a-z]*|--eval|--print)$/i
    : /^-[a-z]*e[a-z]*$/i; // perl -e/-ne/-E, ruby -e
  const takesValue = shell ? /^[-+]o$/
    : python ? /^-[WXQ]$/
    : prog === "node" ? /^(-r|--require|--import|--loader|--experimental-loader)$/
    : /^-[IrM]$/;
  // Code built at run time (a `$(...)` or backtick the outer shell expands) is as unknown as stdin.
  const evaluatesInput = shell ? /\$\(|`|\beval\b|\bsource\b|(^|\s)\.\s/ : /\$\(|`|\bexec\s*\(|\beval\b/;
  for (let i = 0; i < args.length; i++) {
    const a = args[i]!;
    if (a === "-" || (shell && /^-[a-z]*s[a-z]*$/i.test(a))) return false; // the program is read from stdin
    if (python && /^-m[\w.]+$/.test(a)) return true; // -mjson.tool: a module, attached
    if (codeFlag.test(a)) {
      // -m names a module; -c/-e carry the code, which must not just run what arrived on stdin.
      if (python && /m/i.test(a) && !/c/i.test(a)) return true;
      const code = args[i + 1] ?? "";
      return code !== "" && !evaluatesInput.test(code);
    }
    if (takesValue.test(a)) { i++; continue; }
    if (!a.startsWith("-") && !a.startsWith("+")) return true; // a script file: stdin is its input
  }
  return false; // a bare interpreter: stdin is the program
}

/** Strip leading `VAR=val` assignments and an `env`/`command`/`nice`/`time` wrapper to find the real argv0. */
function realArgv0(tokens: string[]): { prog: string | null; rest: string[] } {
  const { prog, at } = argv0At(tokens);
  return { prog, rest: at < 0 ? [] : tokens.slice(at + 1) };
}
/** The real argv0 (basename, lowercased) and its token index, or null and -1 when there is none. */
function argv0At(tokens: string[]): { prog: string | null; at: number } {
  let i = 0;
  while (i < tokens.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(tokens[i]!)) i++; // VAR=val …
  // unwrap a thin launcher prefix (env FOO=bar prog … / command prog … / nice prog … / time prog …)
  while (i < tokens.length && /^(env|command|nice|time|nohup|stdbuf|setsid|exec)$/.test(base(tokens[i]!))) {
    i++;
    while (i < tokens.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(tokens[i]!) || /^-/.test(tokens[i]!))) i++;
  }
  return i < tokens.length ? { prog: base(tokens[i]!), at: i } : { prog: null, at: -1 };
}
/** basename without a path or `.exe` suffix, lowercased. `/usr/bin/RM` → `rm`. */
function base(tok: string): string {
  const b = tok.replace(/\\/g, "/").split("/").pop() ?? tok;
  return b.replace(/\.exe$/i, "").toLowerCase();
}

// ── the graded risk ladder (ADR-0067): T0 read-only · T1 local-mutate · T2 reach-out · T3 destructive ──
const REACH_OUT = new Set(["curl", "wget", "nc", "ncat", "netcat", "scp", "sftp", "rsync", "telnet", "ftp"]);
const DESTRUCTIVE = new Set([
  "rm", "rmdir", "chmod", "chown", "chgrp", "kill", "killall", "pkill", "shred", "truncate", "ssh",
  // Windows delete verbs (cmd builtins + PowerShell cmdlet/alias). Windows shells are case-insensitive;
  // base() already lowercases argv0 and strips `.exe`, so DEL / Del / Remove-Item / remove-item all land
  // on these lowercase entries (issue #449, the "fix first" gap).
  "del", "erase", "rd", "remove-item", "ri",
]);
/** P-CTRL-REMOTE.1 (ADR-0531): a remote lane refuses KNOWN destructive programs outright but lets a human decide
 *  on an unknown one (also T3 here, fail-closed), so the two must be told apart. */
export const isDestructiveProgram = (prog: string): boolean => DESTRUCTIVE.has(prog);
const LOCAL_MUTATE = new Set(["mkdir", "touch", "ln", "cp", "mv", "tee", "sed", "awk", "patch"]);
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
 * flagged; an unparseable/unknown command is T3 (ADR-0067).
 */
export function classifyCommand(cmd: string): ExecClass {
  const raw = (cmd ?? "").trim();
  if (!raw) return { risk: "risky", tier: "T3", key: null, alwaysPrompt: false, reason: "empty/unparseable command" };

  // 1. Catastrophic patterns first — they win over everything, even inside a compound command, a program named by
  //    path or a launcher's payload (#616). (T4)
  const cata = catastrophicIn(raw);
  if (cata) {
    const { prog } = realArgv0(tokenize(raw));
    return { risk: "risky", tier: "T4", key: prog, alwaysPrompt: true, reason: cata.why };
  }

  // 2. Compound / write-capable (pipes, chaining, substitution, redirection) → risky, un-pinnable (T3).
  if (COMPOUND.test(raw)) return { risk: "risky", tier: "T3", key: null, alwaysPrompt: false, reason: "compound or redirecting command" };

  const tokens = tokenize(raw);
  const { prog, rest } = realArgv0(tokens);
  if (!prog) return { risk: "risky", tier: "T3", key: null, alwaysPrompt: false, reason: "no resolvable program" };

  // 3. git — only the read-only subcommands are safe; push/pull/fetch/clone reach out (T2), else local (T1).
  if (prog === "git") {
    const sub = (tokens.find((t, idx) => idx > tokens.indexOf("git") && !t.startsWith("-")) ?? "").toLowerCase();
    if (GIT_READONLY.has(sub)) return { risk: "safe", tier: "T0", key: "git", alwaysPrompt: false, reason: `read-only git ${sub}` };
    const tier: RiskTier = /^(push|pull|clone|remote|submodule)$/.test(sub) ? "T2" : "T1";
    return { risk: "risky", tier, key: "git", alwaysPrompt: false, reason: `git ${sub || "(subcommand)"} may mutate the repo` };
  }

  // 4. officecli (ADR-0306): tier by SUBCOMMAND via OFFICECLI_SUBS, so a read (`view`/`get`) is T0 like
  //    `cat` while a document write is T1 like `cp`. An unrecognized subcommand matches NOTHING here and
  //    falls through to step 6, keeping the fail-closed T3 default the unknown path already gives it.
  if (prog === "officecli") {
    const sub = (rest.find((t) => !t.startsWith("-")) ?? "").toLowerCase();
    const hit = OFFICECLI_SUBS[sub];
    if (hit) return {
      risk: hit.tier === "T0" ? "safe" : "risky",
      tier: hit.tier, key: prog, alwaysPrompt: false,
      reason: `officecli ${sub}: ${hit.why}`,
    };
  }

  // 5. A safe program — unless it trips its dangerous-flag table (find→destructive T3, else local T1).
  if (SAFE_PROGRAMS.has(prog)) {
    const danger = DANGEROUS_FLAGS[prog];
    if (danger && danger.test(raw)) return { risk: "risky", tier: prog === "find" ? "T3" : "T1", key: prog, alwaysPrompt: false, reason: `${prog} with a writing/executing flag` };
    return { risk: "safe", tier: "T0", key: prog, alwaysPrompt: false, reason: `read-only ${prog}` };
  }

  // 6. Everything else is risky (fail-closed) but pinnable by program.
  return { risk: "risky", tier: riskyTier(prog, raw), key: prog, alwaysPrompt: false, reason: `${prog} is not a known read-only command` };
}

/** Split a command into whitespace-separated tokens, honoring simple single/double quotes. */
function tokenize(cmd: string): string[] {
  return tokenSpans(cmd).map((s) => s.text);
}
/** The tokens of `cmd` with the offset just past each one in the original text. */
function tokenSpans(cmd: string): { text: string; end: number }[] {
  const out: { text: string; end: number }[] = [];
  const re = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(cmd))) out.push({ text: m[1] ?? m[2] ?? m[3] ?? "", end: re.lastIndex });
  return out;
}

/** The `eval` tool runs arbitrary code; there's no command string to classify. Always risky, pinnable by
 *  "eval" (so danger-mode / an explicit allow-program can still silence it), never catastrophic. T3 —
 *  arbitrary code can be destructive. */
export function classifyEval(): ExecClass {
  return { risk: "risky", tier: "T3", key: "eval", alwaysPrompt: false, reason: "eval executes arbitrary code" };
}

// ── the unattended loop dial (ADR-0067) ──────────────────────────────────────────────────────────────
// The /goal loop runs with no human to prompt, so risk awareness becomes a STANDING posture: a per-
// command-TYPE ceiling. A command auto-runs in the loop IFF its classified tier ≤ that type's dial AND
// it isn't catastrophic (T4 always blocks). An UNCONFIGURED dial defaults to the SAFEST posture (T0).

/** Command/tool TYPES the dial matrix exposes (the normalizeToolName classes that can mutate/reach out).
 *  read + search are fixed T0 (no dial row). */
export type DialType = "shell" | "edit" | "delete" | "web-fetch" | "web-search" | "subagent";
export const DIAL_TYPES: DialType[] = ["shell", "edit", "delete", "web-fetch", "web-search", "subagent"];
export type LoopDial = Partial<Record<DialType, RiskTier>>;

/** The intrinsic tier of a non-shell tool TYPE (shell's tier is per-command from the classifier). */
export const TOOL_TYPE_TIER: Record<DialType, RiskTier> = {
  shell: "T2",        // (only used as a fallback; real shell calls carry a per-command tier)
  edit: "T1",         // local-mutate
  delete: "T3",       // destructive
  "web-fetch": "T2",  // reach-out
  "web-search": "T2", // reach-out
  subagent: "T2",     // spawns more agent work
};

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
  if (denies(store, cls.key)) return gate;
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
  const cls = classifyExecAsk(toolCall, requestTools);
  if (!cls) return null;
  return execVerdict({ ...store, dangerMode: false }, cls, { turnAllowed: true }) === "allow" ? null : cls.reason;
}

/** P-FLEET.AUTO2 (ADR-0611): the part of the floor Fleet FULL auto-mode still keeps: a program the organization's
 *  managed policy denies (`denyPrograms`, ADR-0068). The user's own switch never widens what the org forbids.
 *  Catastrophic patterns are the user's call in auto-mode; a session grant keeps the whole floor (execFloor). */
export function execManagedDeny(toolCall: unknown, store: ExecStore, ...requestTools: unknown[]): string | null {
  const cls = classifyExecAsk(toolCall, requestTools);
  return cls && denies(store, cls.key) ? `${cls.key ?? "this command"} is denied by your organization's policy` : null;
}

/** The class of an exec permission ask, or null when the ask is not an exec ask. */
function classifyExecAsk(toolCall: unknown, requestTools: readonly unknown[]): ExecClass | null {
  const name = askToolName(toolCall, ...requestTools);
  const cmd = execCommand(toolCall, name);
  if (cmd === null && !EXEC_TOOLS.test(name)) return null;
  return /\beval\b/.test(name) ? classifyEval() : classifyCommand(cmd ?? name);
}

/** P-EXEC.2 (ADR-0110): omp (≥16.1) delivers its per-tool "Approve/Deny" approval — and plan-mode
 *  approval — as an ACP FORM elicitation whose single `value` property carries the option strings. Pick
 *  the affirmative option to ACCEPT (this elicitation is a redundant INNER gate that only fires after our
 *  own `session/request_permission` gate already allowed the call), or null to DECLINE — a custom
 *  question with no affirmative option must NOT be auto-answered. Pure; matches whole words only so a
 *  "Deny"-only set never counts as approval. */
export function elicitationApproval(options: readonly unknown[]): string | null {
  const opts = (options ?? []).filter((v): v is string => typeof v === "string");
  return opts.find((v) => /\b(approve|allow|yes|proceed|accept)\b/i.test(v)) ?? null;
}

/** P-FLEET.L15 (ADR-0338): the ACP response to omp's form elicitation.
 *  `decline` is the fail-closed default: omp reads anything that is not an explicit accept as a denial. */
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

/** Answer omp's form elicitation by accepting the affirmative option.
 *
 *  This is a REDUNDANT inner gate: it only fires after our authoritative `session/request_permission` gate
 *  already allowed the call, so accepting here re-states a decision a human or an explicit auto-approve
 *  policy already made. A form with no affirmative option is a custom question rather than an approval, and
 *  gets `decline` instead of a synthesized answer, which matches the pre-capability behavior.
 *
 *  The RESPONSE SHAPE is load-bearing too: omp wants `{ action: "accept", content: { value } }`. Returning
 *  a bare `{ value }`, or `{}`, is read as "denied by user" with no prompt shown anywhere. */
export function elicitationAnswer(params: unknown): ElicitationAnswer {
  const approve = elicitationApproval(elicitationOptions(params));
  return approve ? { action: "accept", content: { value: approve } } : { action: "decline" };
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
export function loadExec(): ExecStore {
  try { return existsSync(FILE) ? JSON.parse(readFileSync(FILE, "utf8")) : {}; } catch { return {}; }
}
function saveExec(s: ExecStore): void {
  try { writeFileSync(FILE, JSON.stringify(s, null, 2), "utf8"); } catch { /* best-effort; never break a turn */ }
}

/** Read-side: the live (managed-clamped) exec store. */
export function execStore(): ExecStore {
  return clampExec(loadExec(), managedConfig().config?.security?.exec);
}
/** Write-side: persist the user's choice (allow-once/allow-turn/deny are no-ops on disk). */
export function recordExec(cls: ExecClass, choice: ExecChoice): void {
  saveExec(applyExecChoice(loadExec(), cls, choice));
}
