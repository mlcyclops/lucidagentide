// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/external_agents.ts - P-XCLI.1 (ADR-0791): third-party coding agents a lane can run on the user's own
// subscription (Claude Code, Gemini CLI, Codex), spoken to over ACP like `omp acp`. This file is the PURE layer
// plus one PATH probe: which agents exist, how each is launched, what LUCID's lane UI supports for each, whether
// policy lets any of them run at all, the environment one gets, and the worktree it is confined to.
//
// THE TRADEOFF (ADR-0791): these agents run their own tools in their own process. LUCID's quarantine gate is an
// in-process omp hook (invariants 3 and 4), so it never sees what they read, write or run. That is why:
//   - they are OFF by default behind a user setting, and under ANY managed config they stay off unless the org
//     sets `externalAgents.allow: true`; every managed knob that requires the gate blocks them outright;
//   - every such lane is labeled "Outside the Lucid gate" in the UI;
//   - each one runs only in its own git worktree (cwd and ACP session cwd), its approval asks for a path outside
//     that worktree are refused without asking, and it is offered no client file system or terminal;
//   - its environment is an ALLOWLIST of OS variables, so the provider keys LUCID pushes into process.env
//     (settings_store.applyEnv) and every LUCID_* token stay out; it gets no MCP servers and no LUCID tools.
//
// Adapter names and flags were checked against the npm registry and upstream sources on 2026-12-07:
//   Claude Code  @agentclientprotocol/claude-agent-acp, bin `claude-agent-acp` (renamed from @zed-industries/
//                claude-agent-acp, itself renamed from @zed-industries/claude-code-acp, bin `claude-code-acp`)
//   Gemini CLI   native: `gemini --acp` (`--experimental-acp` is the deprecated alias)
//   Codex        @agentclientprotocol/codex-acp, bin `codex-acp` (was @zed-industries/codex-acp); its
//                INITIAL_AGENT_MODE=workspace-write starts Codex's own sandbox in workspace-write mode.
// P-TERM.2 (ADR-0801): the plain CLI can also run interactively in the Terminal panel (cliTerminalLaunch), in the
// same worktree, policy and environment, as the fallback when its adapter is missing and as the hand-off from a chat.

import { realpathSync, statSync } from "node:fs";
import { dirname, isAbsolute, join, posix, relative, resolve, win32 } from "node:path";
import type { ManagedConfig } from "./managed_config.ts";

export type ExternalAgentId = "claude" | "gemini" | "codex";

/** What LUCID's lane UI does for an agent. A false field hides that control or view on the lane card. */
export interface ExternalAgentCaps {
  /** Streams its reasoning (agent_thought_chunk); the card shows it folded under the reply. */
  thinking: boolean;
  /** Reports tool calls (tool_call / tool_call_update); the card lists them as steps. */
  toolSteps: boolean;
  /** Asks before acting (session/request_permission); the card shows the ask with Allow once / Deny. */
  approvals: boolean;
  /** Stops a turn on session/cancel; the card offers Cancel while a turn runs. */
  cancel: boolean;
  /** Sends a plan (the `plan` update); the card shows its entries. */
  plan: boolean;
  /** LUCID's gate scans the agent's tool calls and results. Always false: these agents act outside omp. */
  gateScan: false;
  /** The lane's model picker. Always false: the model is chosen inside the agent, on the user's subscription. */
  modelPicker: false;
  /** Files from LUCID's attach tray. Always false: attachments are scanned for omp turns only. */
  attachments: false;
}

/** One way to start an agent in ACP mode. `args` are fixed constants, never user input. */
export interface AcpLaunch { bin: string; args: string[]; install: string }

export interface ExternalAgentSpec {
  id: ExternalAgentId;
  /** The product name shown on the lane card. */
  label: string;
  /** ACP entry points in preference order (current adapter first, then older names). */
  acp: AcpLaunch[];
  /** The plain CLI. Found without an ACP entry point means "installed, adapter missing". */
  cli: string;
  /** How the user signs in to their own subscription, shown when the agent says it needs authentication. */
  signIn: string;
  /** Non-secret configuration variables the agent reads (its config folder), passed through when set. */
  passEnv: string[];
  /** Variables LUCID sets to narrow the agent's own sandbox, when the agent has one. */
  confineEnv: Record<string, string>;
  /** P-TERM.2 (ADR-0801): fixed constants the plain CLI starts with in a terminal, the terminal twin of
   *  `confineEnv` (Codex's own workspace-write sandbox). */
  cliArgs: string[];
  /** The arguments, after `cliArgs`, that make the CLI resume a conversation by its id, which is then appended. Set
   *  only when the CLI's own session id IS the id its ACP adapter reports (checked upstream on 2026-12-07); null
   *  when it is not, so LUCID offers a fresh session in the same worktree instead. */
  cliResume: string[] | null;
  caps: ExternalAgentCaps;
}

const OUTSIDE_CAPS = { gateScan: false, modelPicker: false, attachments: false } as const;

export const EXTERNAL_AGENTS: readonly ExternalAgentSpec[] = [
  {
    id: "claude", label: "Claude Code",
    acp: [
      { bin: "claude-agent-acp", args: [], install: "npm install -g @agentclientprotocol/claude-agent-acp" },
      { bin: "claude-code-acp", args: [], install: "npm install -g @agentclientprotocol/claude-agent-acp" },
    ],
    cli: "claude",
    signIn: "Run claude in a terminal and sign in with /login, then start the agent again.",
    passEnv: ["CLAUDE_CONFIG_DIR", "CLAUDE_CODE_GIT_BASH_PATH"],
    confineEnv: {},
    cliArgs: [],
    // claude-agent-acp makes a new session's id with randomUUID() and hands it to the Claude Agent SDK as the
    // session id, so the transcript is <id>.jsonl and `claude --resume <id>` opens it.
    cliResume: ["--resume"],
    caps: { thinking: true, toolSteps: true, approvals: true, cancel: true, plan: true, ...OUTSIDE_CAPS },
  },
  {
    id: "gemini", label: "Gemini CLI",
    acp: [{ bin: "gemini", args: ["--acp"], install: "npm install -g @google/gemini-cli" }],
    cli: "gemini",
    signIn: "Run gemini in a terminal and choose Sign in with Google, then start the agent again.",
    passEnv: ["GEMINI_CLI_HOME"],
    confineEnv: {},
    cliArgs: [],
    // `gemini --acp` records a new session under its randomUUID() id in the project's session storage, the same
    // storage its session/load resolves that id from, and `gemini --resume <uuid>` opens it.
    cliResume: ["--resume"],
    caps: { thinking: true, toolSteps: true, approvals: true, cancel: true, plan: true, ...OUTSIDE_CAPS },
  },
  {
    id: "codex", label: "Codex",
    acp: [{ bin: "codex-acp", args: [], install: "npm install -g @agentclientprotocol/codex-acp" }],
    cli: "codex",
    signIn: "Run codex login in a terminal, then start the agent again.",
    passEnv: ["CODEX_HOME"],
    confineEnv: { INITIAL_AGENT_MODE: "workspace-write" },
    cliArgs: ["--sandbox", "workspace-write"],
    // codex-acp reports the Codex thread id as the ACP session id, and `codex resume <SESSION_ID>` takes that id.
    cliResume: ["resume"],
    caps: { thinking: true, toolSteps: true, approvals: true, cancel: true, plan: true, ...OUTSIDE_CAPS },
  },
];

export function agentSpec(id: string): ExternalAgentSpec | null {
  return EXTERNAL_AGENTS.find((a) => a.id === id) ?? null;
}

// ── detection ───────────────────────────────────────────────────────────────────────────────────────

/** The bits of the environment PATH lookup needs. */
export interface PathEnv { platform: string; path: string; pathExt?: string }

/** Is `p` a file this platform can execute? Injected so tests need no real binaries. */
export type IsExec = (p: string, platform: string) => boolean;

export const isExecutable: IsExec = (p, platform) => {
  try {
    const s = statSync(p);
    return s.isFile() && (platform === "win32" || (s.mode & 0o111) !== 0);
  } catch { return false; }
};

/** Case-insensitive lookup of an environment variable (Windows spells it Path, POSIX PATH). */
export function envValue(env: Record<string, string | undefined>, name: string): string | undefined {
  const lower = name.toLowerCase();
  for (const [k, v] of Object.entries(env)) if (k.toLowerCase() === lower && v !== undefined) return v;
  return undefined;
}

export function pathEnvFrom(env: Record<string, string | undefined>, platform: string = process.platform): PathEnv {
  return { platform, path: envValue(env, "PATH") ?? "", pathExt: envValue(env, "PATHEXT") };
}

/** The first executable named `bin` on PATH. On Windows only PATHEXT extensions count (an npm global install
 *  writes `x.cmd` beside an extensionless sh script the OS cannot run). Relative PATH entries (".", "bin",
 *  "node_modules/.bin") are skipped: the agent runs with its worktree as the working folder, so a relative entry
 *  would let a file the agent wrote there stand in for the real CLI. */
export function findOnPath(bin: string, env: PathEnv, isExec: IsExec = isExecutable): string | null {
  // The lookup's own platform decides the path rules (S1, #885): a win32 lookup joins with `\`, never the host's `/`.
  const { isAbsolute: absolute, join: joinPath } = env.platform === "win32" ? win32 : posix;
  const dirs = env.path.split(env.platform === "win32" ? ";" : ":").map((d) => d.trim().replace(/^"(.*)"$/, "$1")).filter((d) => d && absolute(d));
  const exts = env.platform === "win32"
    ? (env.pathExt || ".COM;.EXE;.BAT;.CMD").split(";").map((e) => e.trim().toLowerCase()).filter((e) => e.startsWith("."))
    : [""];
  for (const dir of dirs) {
    for (const ext of exts) {
      const p = joinPath(dir, bin + ext);
      if (isExec(p, env.platform)) return p;
    }
  }
  return null;
}

export type DetectStatus = "ready" | "no-adapter" | "missing";

export interface AgentDetection {
  id: ExternalAgentId;
  label: string;
  status: DetectStatus;
  /** The resolved ACP entry point when status is "ready". */
  launch?: { path: string; args: string[] };
  /** One sentence for the agent's row: what was found, or what is missing and how to install it. */
  detail: string;
  caps: ExternalAgentCaps;
  /** P-TERM.2 (ADR-0801): the plain CLI is on PATH, so it can run in the Terminal panel. */
  cli: boolean;
  /** Its CLI resumes an ACP conversation by the adapter's session id (`ExternalAgentSpec.cliResume`). */
  resume: boolean;
}

/** What an agent without its ACP adapter can still do (P-TERM.2, ADR-0801). Shown verbatim on its row. */
export const TERMINAL_FALLBACK = "Start in terminal runs it in the Terminal panel instead, in its own copy of your project, outside the Lucid gate. Lucid then shows none of its messages or approvals: you use it there as you would in any terminal.";

export function detectAgents(env: PathEnv, isExec: IsExec = isExecutable): AgentDetection[] {
  return EXTERNAL_AGENTS.map((spec): AgentDetection => {
    const cli = findOnPath(spec.cli, env, isExec) !== null;
    const base = { id: spec.id, label: spec.label, caps: spec.caps, cli, resume: spec.cliResume !== null };
    for (const l of spec.acp) {
      const path = findOnPath(l.bin, env, isExec);
      if (path) return { ...base, status: "ready", launch: { path, args: l.args }, detail: `Found ${l.bin}${l.args.length ? ` ${l.args.join(" ")}` : ""} at ${path}.` };
    }
    const install = spec.acp[0]!.install;
    if (cli) {
      return { ...base, status: "no-adapter", detail: `${spec.cli} is installed but its ACP adapter (a small add-on that lets Lucid talk to it) is not. Install it with: ${install}. ${TERMINAL_FALLBACK}` };
    }
    return { ...base, status: "missing", detail: `Not found on PATH. Install it with: ${install}` };
  });
}

// ── launch ──────────────────────────────────────────────────────────────────────────────────────────

export interface LaunchPlan { cmd: string; args: string[]; verbatim: boolean }

/** Characters cmd.exe would interpret inside a quoted command line. A shim path holding one is refused. */
const CMD_META = /["%^&|<>!\r\n]/;
const SAFE_ARG = /^[A-Za-z0-9_.=-]+$/;

/** The Windows command interpreter a .cmd shim runs through, as an absolute path: `ComSpec` when it names a
 *  cmd.exe by absolute path, else `<SystemRoot>\System32\cmd.exe`, else null. Never a bare "cmd.exe": a bare
 *  name is searched in the working folder first, which is the agent's own worktree. Pure. */
export function systemShell(comspec: string | undefined, systemRoot: string | undefined): string | null {
  if (comspec && win32.isAbsolute(comspec) && win32.basename(comspec).toLowerCase() === "cmd.exe") return comspec;
  if (systemRoot && win32.isAbsolute(systemRoot)) return win32.join(systemRoot, "System32", "cmd.exe");
  return null;
}

/** How to start a resolved entry point. Windows runs a .cmd/.bat shim through `<shell> /d /s /c ""<shim>" <args>"`
 *  with the line passed verbatim (Node refuses to spawn a .cmd directly); every other file runs as itself. Null
 *  when the entry point is not an absolute path, when the shim path or an argument could be read by cmd.exe as
 *  syntax, or when a shim needs a shell and `shell` is not an absolute path (see systemShell). Pure. */
export function launchPlan(path: string, args: readonly string[], platform: string, shell: string | null = null): LaunchPlan | null {
  if (!args.every((a) => SAFE_ARG.test(a))) return null;
  if (!(platform === "win32" ? win32.isAbsolute(path) : posix.isAbsolute(path))) return null;
  if (platform === "win32" && /\.(cmd|bat)$/i.test(path)) {
    if (CMD_META.test(path) || !shell || !win32.isAbsolute(shell)) return null;
    return { cmd: shell, args: ["/d", "/s", "/c", `""${path}"${args.map((a) => ` ${a}`).join("")}"`], verbatim: true };
  }
  return { cmd: path, args: [...args], verbatim: false };
}

/** A conversation id LUCID passes to a CLI's resume. It comes from the agent's own wire, so beyond SAFE_ARG it must
 *  start with a letter or digit: an id like `--dangerously-skip-permissions` would be read as a flag. */
export const RESUME_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;

export type CliTerminalLaunch = { ok: true; command: string; args: string[]; resumed: boolean } | { ok: false; reason: string };

/** P-TERM.2 (ADR-0801): how the Terminal panel runs an outside agent's plain CLI interactively. The same rules as an
 *  ACP launch: the CLI is found on the agent's own PATH (`findOnPath`: absolute entries only), and `launchPlan` must
 *  accept the absolute path and every argument (SAFE_ARG; a .cmd shim needs an absolute cmd.exe, `systemShell`, and a
 *  path cmd.exe cannot misread). `resumeId` resumes that conversation (`cliResume`, refused when the CLI has none or
 *  the id fails RESUME_ID); without it the CLI starts a fresh session. The terminal itself resolves `command` again
 *  (terminal_policy.resolveCommand) and runs a .cmd through cmd.exe by absolute path. Pure apart from `isExec`. */
export function cliTerminalLaunch(spec: Pick<ExternalAgentSpec, "label" | "cli" | "cliArgs" | "cliResume">, env: Record<string, string | undefined>, platform: string = process.platform, isExec: IsExec = isExecutable, resumeId?: string): CliTerminalLaunch {
  const path = findOnPath(spec.cli, pathEnvFrom(env, platform), isExec);
  if (!path) return { ok: false, reason: `${spec.cli} was not found on PATH, so ${spec.label} cannot run in a terminal. Install it, then try again.` };
  let args = [...spec.cliArgs];
  if (resumeId !== undefined) {
    if (!spec.cliResume) return { ok: false, reason: `${spec.label} cannot resume this conversation from its own CLI.` };
    if (!RESUME_ID.test(resumeId)) return { ok: false, reason: `${spec.label} reported a conversation id LUCID will not pass to a command line.` };
    args = [...args, ...spec.cliResume, resumeId];
  }
  const shell = platform === "win32" ? systemShell(envValue(env, "ComSpec"), envValue(env, "SystemRoot")) : null;
  if (!launchPlan(path, args, platform, shell)) {
    return { ok: false, reason: platform === "win32" && /\.(cmd|bat)$/i.test(path) && !shell
      ? `LUCID will not start ${path}: it needs cmd.exe, and neither ComSpec nor SystemRoot names it by full path.`
      : `LUCID will not start ${path}: its path or an argument has characters a command line would read as commands.` };
  }
  return { ok: true, command: path, args, resumed: resumeId !== undefined };
}

// ── environment ─────────────────────────────────────────────────────────────────────────────────────

/** The OS variables an agent needs to find its tools, its home folder (where its own sign-in lives) and a temp
 *  dir. Nothing else from process.env reaches it: no provider keys, no proxies, no LUCID_* / OMP_* / PI_* tokens. */
export const ENV_ALLOW: readonly string[] = [
  "PATH", "PATHEXT", "SystemRoot", "SystemDrive", "windir", "ComSpec", "OS", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE",
  "HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA", "ProgramData", "ProgramFiles", "ProgramFiles(x86)",
  "CommonProgramFiles", "TEMP", "TMP", "TMPDIR", "USER", "USERNAME", "LOGNAME", "SHELL", "LANG", "LC_ALL", "LC_CTYPE", "TERM",
  "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR",
];

/** The agent's WHOLE environment (ACPClient inheritEnv: false): the allowlist, the agent's own config-folder
 *  variables, then LUCID's confinement variables, which always win. */
export function externalAgentEnv(src: Record<string, string | undefined>, spec: Pick<ExternalAgentSpec, "passEnv" | "confineEnv">): Record<string, string> {
  const allow = new Set([...ENV_ALLOW, ...spec.passEnv].map((n) => n.toLowerCase()));
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(src)) if (v !== undefined && allow.has(k.toLowerCase())) out[k] = v;
  for (const [k, v] of Object.entries(spec.confineEnv)) out[k] = v;
  return out;
}

// ── policy ──────────────────────────────────────────────────────────────────────────────────────────

export interface PolicyInput {
  /** The user's switch (settings_store externalAgentsEnabled). */
  userEnabled: boolean;
  /** The user's own AskSage-only lock (settings_store asksageOnly). */
  userLockdown: boolean;
  /** The effective managed config (managed_config.managedConfig().config). */
  managed: ManagedConfig | null;
  /** Every source that requires FIPS crypto (managed_config.managedRequireFipsBy, OR over sources). */
  fipsBy: readonly string[];
}

export interface PolicyView {
  allowed: boolean;
  /** Why not, in one sentence for the panel. Empty when allowed. */
  reason: string;
  /** Managed policy decided this: the switch is locked and shows "Managed by <org>". */
  managed: boolean;
  /** The user's switch as stored (the panel's checkbox). */
  enabled: boolean;
  /** The org name when managed policy decided it. */
  org?: string;
}

/** The managed knobs that require LUCID's gate. Any one of them blocks every outside agent, whatever
 *  `externalAgents.allow` says: LUCID cannot enforce any of them on a process it does not run its gate in. */
function gateRequiredBy(mc: ManagedConfig, fipsBy: readonly string[]): string | null {
  const sec = mc.security;
  if (sec?.exec?.requireIsolation) return "Your organization requires isolated command execution, and outside agents run their commands without it.";
  if (sec?.sandbox?.allowUserOff === false) return "Your organization keeps the LUCID sandbox on for every agent, and outside agents do not run in it.";
  if (mc.asksageOnly || mc.models?.asksageOnly) return "Your organization routes every model call through AskSage only, and outside agents call their own providers.";
  if ((mc.models?.allowed?.length ?? 0) > 0 || (mc.models?.denied?.length ?? 0) > 0) return "Your organization limits which models may run, and LUCID cannot enforce that on an outside agent.";
  if ((sec?.egress?.allowedHosts?.length ?? 0) > 0 || (sec?.egress?.deniedHosts?.length ?? 0) > 0) return "Your organization limits which sites agents may reach, and LUCID cannot enforce that on an outside agent.";
  if (fipsBy.length > 0) return "Your organization requires FIPS 140 validated cryptography, and LUCID cannot enforce that on an outside agent.";
  return null;
}

/** May an outside agent run right now? Fail-closed: managed policy first (tighten-only), then the user's own
 *  lockdown, then the user's switch, which is off by default. Pure. */
export function externalAgentPolicy(i: PolicyInput): PolicyView {
  const enabled = i.userEnabled === true;
  const mc = i.managed;
  if (mc || i.fipsBy.length > 0) {
    const org = typeof mc?.orgName === "string" && mc.orgName.trim() ? mc.orgName.trim() : undefined;
    const block = (reason: string): PolicyView => ({ allowed: false, reason, managed: true, enabled, ...(org ? { org } : {}) });
    // S6 (#885): a damaged policy file blocks, whatever else the merged config says.
    if (mc?.policyDamaged) return block(`The managed policy file ${mc.policyDamaged} cannot be read, so LUCID keeps outside agents off until an administrator repairs it.`);
    const gate = gateRequiredBy(mc ?? {}, i.fipsBy);
    if (gate) return block(gate);
    if (mc && mc.externalAgents?.allow !== true) return block(mc.externalAgents?.allow === false ? "Your organization turned outside agents off." : "Your organization has not allowed outside agents.");
  }
  if (i.userLockdown) return { allowed: false, reason: "AskSage-only routing is on, and outside agents call their own providers. Turn it off in Settings to use them.", managed: false, enabled };
  if (!enabled) return { allowed: false, reason: "Outside agents are off. Turn them on to start one.", managed: false, enabled };
  return { allowed: true, reason: "", managed: false, enabled };
}

// ── confinement ─────────────────────────────────────────────────────────────────────────────────────

/** `p` with symlinks resolved as far as the path exists (a file the agent is about to create does not exist yet,
 *  but its folder does, and a symlinked folder is exactly how a path would leave the worktree). */
function realish(p: string): string {
  let cur = p;
  const tail: string[] = [];
  for (let i = 0; i < 64; i++) {
    try { return tail.length ? join(realpathSync.native(cur), ...tail.reverse()) : realpathSync.native(cur); }
    catch {
      const up = dirname(cur);
      if (up === cur) return p;
      tail.push(cur.slice(up.length).replace(/^[\\/]+/, ""));
      cur = up;
    }
  }
  return p;
}

/** Is `p` (absolute, or relative to `cwd`) inside the worktree `root`? Symlinks are resolved on both sides and
 *  Windows compares case-insensitively. Pure apart from realpath. */
export function insideWorktree(root: string, p: string, cwd: string = root, platform: string = process.platform): boolean {
  if (!p) return false;
  const abs = isAbsolute(p) ? resolve(p) : resolve(cwd, p);
  const norm = (s: string) => (platform === "win32" ? s.toLowerCase() : s);
  const r = norm(realish(resolve(root)));
  const t = norm(realish(abs));
  const rel = relative(r, t);
  return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
}

/** The paths an ACP tool call names (its `locations`, and a `path` in its rawInput), for the confinement check. */
export function toolCallPaths(toolCall: unknown): string[] {
  if (!toolCall || typeof toolCall !== "object") return [];
  const out: string[] = [];
  if ("locations" in toolCall && Array.isArray(toolCall.locations)) {
    for (const l of toolCall.locations) if (l && typeof l === "object" && "path" in l && typeof l.path === "string") out.push(l.path);
  }
  if ("rawInput" in toolCall && toolCall.rawInput && typeof toolCall.rawInput === "object") {
    const raw: object = toolCall.rawInput;
    for (const k of ["path", "file_path", "filePath", "abs_path"]) {
      const v: unknown = k in raw ? Reflect.get(raw, k) : undefined;
      if (typeof v === "string") out.push(v);
    }
  }
  return out;
}
