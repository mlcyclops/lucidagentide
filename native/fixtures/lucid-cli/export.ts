// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the golden files beside this script from the TypeScript launcher (harness/launcher/lucid_acp.ts): the help
// text and what `lucid stats` prints for session.jsonl. native/crates/lucid-cli compares its own output with them.
// Also the omp arguments of each mode, the appended policy texts and the refusal words, from the launcher's builders.
// Run: ~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { MASTER_APPENDED_POLICY, cliMasterSession } from "../../../desktop/master_extensions.ts";
import { partLabel, protectionRefusal } from "../../../harness/omp/protection_refusal.ts";
import { AGENT_SESSION, chatSession, LANE_SESSION, sessionArgs, SIDE_SESSION, TERMINAL_SESSION } from "../../../harness/launcher/omp_start.ts";
import { tuiEngineWanted } from "../../../harness/launcher/tui_attach.ts";
import { NoopBackend } from "../../../harness/runs/sandbox_exec.ts";

const here = import.meta.dir;
const launcher = join(here, "..", "..", "..", "harness", "launcher", "lucid_acp.ts");
const session = join(here, "session.jsonl");
// The home folder is this one, so the session shows as `~/session.jsonl` and no rate limits are found. The launcher's
// start folder goes to a scratch folder. Without node_modules Bun fetches the packages into `.bun` here: removed at the end.
const scratch = mkdtempSync(join(tmpdir(), "lucid-cli-export-"));
const env = { ...process.env, HOME: here, LUCID_DATA_ROOT: scratch };
const run = (...args: string[]) => {
  const r = spawnSync(process.execPath, [launcher, ...args], { env, cwd: here });
  if (r.status !== 0) throw new Error(`lucid ${args.join(" ")}: exit ${r.status}\n${r.stderr}`);
  return r;
};
try {
  writeFileSync(join(here, "help.txt"), run("--help").stderr);
  writeFileSync(join(here, "stats.txt"), run("stats", "--session", session).stdout);
  writeFileSync(join(here, "stats.json"), run("stats", "--json", "--session", session).stdout);
  writeFileSync(join(here, "stats_budgets.json"), run("stats", "--json", "--budgets", "--session", session).stdout);
  writeFileSync(join(here, "stats_none.json"), run("stats", "--json", "--session", join(here, "missing.jsonl")).stdout);
  // `lucid check` with tests/fake_sidecar.sh of the crate as the scanner's Python: what it prints and its exit code
  // for each way the sidecar answers or fails. `no_python_file` names a file that is not there.
  const fake = join(here, "..", "..", "crates", "lucid-cli", "tests", "fake_sidecar.sh");
  const modes = ["ok", "noisy", "error", "error_null", "malformed", "no_version", "garbage_exit", "wrong_id_exit", "exit3", "killed", "hang"];
  const check: Record<string, { code: number | null; stdout: string }> = {};
  for (const mode of [...modes, "no_python_file"]) {
    const python = mode === "no_python_file" ? join(here, "no-such-python") : fake;
    const r = spawnSync(process.execPath, [launcher, "check"], { env: { ...env, SCANNER_PYTHON: python, SCANNER_FAKE: mode }, cwd: here });
    check[mode] = { code: r.status, stdout: r.stdout.toString() };
  }
  writeFileSync(join(here, "check.json"), `${JSON.stringify(check, null, 2)}\n`);

  // The omp arguments of each mode (argv.json), the policy texts (native/crates/lucid-cli/policy/) and the refusal
  // words (refusal.json), from the launcher's own builders. The launcher is loaded here and not at the top: loading it
  // makes LUCID's start folder, which goes to scratch only once the variable is set.
  process.env.LUCID_DATA_ROOT = scratch;
  const root = join(here, "..", "..", "..");
  const { APPENDED_POLICY, buildAcpArgs, buildRpcArgs, buildTuiArgs, repoRoot, runTui, tuiAttended } = await import(launcher);
  const refusalSource = join(root, "harness", "omp", "protection_refusal.ts");
  const repo: string = repoRoot();
  // The checkout's path reads as a fixed one, so the file is the same wherever it is made.
  const fixed = (args: string[]) => args.map((a) => a.split(repo).join("/opt/lucid"));
  const json = (v: unknown) => `${JSON.stringify(v, null, 1)}\n`;
  const prompt = ["--model", "haiku", "-p", "hi"];
  const headless = cliMasterSession({ hasMain: false, creator: false, codeGraph: false });
  const window = cliMasterSession({ hasMain: true, creator: true, codeGraph: true });
  writeFileSync(join(here, "argv.json"), json({
    session: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt })),
    session_attached_headless: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: headless })),
    session_attached_window: fixed(buildTuiArgs({ repo, welcome: true, passthru: prompt, engine: window })),
    session_own_config: fixed(buildTuiArgs({ repo, passthru: ["--config", "/mine.yml", "--", "--config is a word here"] })),
    acp: fixed(buildAcpArgs({ repo })),
    acp_isolate: fixed(buildAcpArgs({ repo, isolate: true })),
    rpc: fixed(buildRpcArgs({ repo, passthru: ["--mode", "rpc", "--resume", "s1"] })),
  }));
  const policy = join(root, "native", "crates", "lucid-cli", "policy");
  writeFileSync(join(policy, "appended.txt"), APPENDED_POLICY);
  writeFileSync(join(policy, "master.txt"), MASTER_APPENDED_POLICY);
  const unprinted: number[][] = [];
  for (let c = 0; c <= 0x10ffff; c++) {
    if ((c >= 0xd800 && c <= 0xdfff) || c === 0x3f || partLabel(String.fromCodePoint(c)) !== "?") continue;
    const last = unprinted.at(-1);
    if (last && last[1] === c - 1) last[1] = c; else unprinted.push([c, c]);
  }
  const labels = /const LABELS[^{]*\{([^}]*)\}/.exec(readFileSync(refusalSource, "utf8"))![1]!;
  const names = [...labels.matchAll(/^\s*"?([\w.]+)"?:/gm)].map((m) => m[1]!);
  const cases: [string[], "absent" | "foreign" | "one of" | "silent"][] = [
    [[], "absent"], [["security_extension.ts"], "absent"], [["mcp_result_gate", "session_config.yml"], "absent"],
    [["mine.ts", "a\u001b[2Jb\u202e"], "foreign"], [["session_guard_extension"], "silent"],
    [["checkin_extension", "commit_gate_extension"], "one of"], [["checkin_extension"], "one of"],
  ];
  writeFileSync(join(here, "refusal.json"), json({
    unprinted: unprinted.map(([from, to]) => `${from!.toString(16)}-${to!.toString(16)}`),
    labels: names.map((n) => [n, partLabel(n)]),
    refusals: cases.map(([parts, why]) => ({ parts, why, text: protectionRefusal(parts, why) })),
  }));

  // looser.json: what the TypeScript rules decide for many inputs. tests/looser.rs puts the same inputs through the Rust
  // rules and counts the cases where Rust lets through what the TypeScript refuses.
  const places = (x: string[]): string[][] => [x, ["-p", "hi", ...x], [...x, "-p", "hi"], ["--", ...x], [...x, "--", "-p"], ["--model", ...x],
    ["--model", "--", ...x], ["--model=x", "--", ...x], ["--append-system-prompt", "--", ...x], ["--resume", "--", ...x], ["-p", "--", "--", ...x], ["--model", "--", "--", ...x]];
  const flags = ["-e", "--extension", "--hook", "--trusted-extension", "-e=/x.ts", "--extension=/x.ts", "--hook=", "--trusted-extension=/a=b.ts",
    "-E", "-ex", "e", "--e", "--extensions", "--hook-x", "--no-hook", "--hooks=1", "-extension", " --hook", "--hook ", "--trusted-extensions=/x.ts"];
  const settings = [["--config", "/mine.yml"], ["--config=/mine.yml"], ["--configure"], ["--attended", "--config", "/mine.yml"], ["--no-engine"]];
  // Tokens omp treats in its own ways around a `--`, each before and after the settings and some extension options.
  const odd = [["--plan"], ["-"], ["--nope"], ["--model"], ["--lucid-extensions"], ["--lucid-agent-tools"], ["--="], ["--=x"], ["--profile"], ["--profile", "p"]];
  const around = [...settings, ["-e", "/x.ts"], ["--hook=/x.ts"], ["--trusted-extension=/a=b.ts"]]
    .flatMap((x) => odd.flatMap((t) => [[...t, "--", ...x], [...x, ...t], [...x, ...t, "--", "-p"]]));
  // Handed on as typed by both launchers.
  const handedOn = [["--append-system-prompt", "x"], ["--system-prompt", "x"], ["--plugin-dir", "/p"], ["--skill", "/s"], ["--approval-mode", "yolo"], ["--yolo"], ["--auto-approve"]]
    .flatMap((x) => [x, ["-p", "hi", ...x], ["--config", "/mine.yml", ...x]]);
  // omp's own option parser and tables, loaded after the launcher for the same reason: where omp ends the options
  // of a start, and which of its options never take the next argument.
  const { parseArgs } = await import("@oh-my-pi/pi-coding-agent/cli/args");
  const { extractProfileFlags } = await import("@oh-my-pi/pi-coding-agent/cli/profile-bootstrap");
  const { BOOLEAN_FLAGS, OPTIONAL_FLAGS } = await import("@oh-my-pi/pi-coding-agent/cli/flag-tables");
  const ownSettings = join(repo, "harness", "omp", "session_config.yml");
  /** omp's reading of a start's arguments, its profile step first as in omp: "u", omp ends with a usage error; "f",
   *  it loads code LUCID did not name; "s", the last settings file is not LUCID's; "g", none of these. */
  const reading = (args: string[]): "u" | "f" | "s" | "g" => {
    let read: { extensions?: string[]; hooks?: string[]; trustedExtensions?: string[]; config?: string[] };
    try { read = parseArgs(extractProfileFlags(args).argv); } catch { return "u"; }
    const lucids = args.slice(0, args.indexOf("--append-system-prompt")).filter((a) => a === "--trusted-extension").length;
    if ((read.extensions?.length ?? 0) + (read.hooks?.length ?? 0) > 0 || (read.trustedExtensions?.length ?? 0) !== lucids) return "f";
    return read.config?.at(-1) === ownSettings ? "g" : "s";
  };
  const sessionArgv = [];
  let head: string[] | undefined;
  for (const passthru of [[], ...flags.flatMap((f) => places([f])), ...flags.slice(0, 4).flatMap((f) => places([f, "/x.ts"])), ...settings.flatMap(places), ["-p", "x", "--", "-e", "/x.ts", "--hook"], ...around, ...handedOn]) {
    let spawned = 0;
    let said = "";
    const code = await runTui({
      passthru, env: { ...env, LUCID_TUI_ENGINE: "0", LUCID_OMP_BIN: process.execPath }, cwd: scratch, attach: async () => null, scannerProbe: async () => ({ ok: true }),
      sandbox: { ok: true, backend: new NoopBackend(), disclosed: true }, stderr: (t: string) => { said += t; },
      spawnFn: () => { spawned++; return { on(ev: string, cb: (a: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } }; },
    });
    if ((code === 2) === (spawned > 0)) throw new Error(`${JSON.stringify(passthru)}: exit ${code}, ${spawned} starts\n${said}`);
    // The arguments of a start, as runTui builds them: without lucid's own flags. The policy text is one word here.
    const rest = tuiEngineWanted({}, tuiAttended({}, passthru).passthru).passthru;
    // Every start has the same arguments up to the policy (`head`), so a case holds what follows them (`tail`).
    const built: string[] = buildTuiArgs({ repo, welcome: true, passthru: rest });
    // What omp reads out of each argument list the Rust rule may build: the user's arguments as they are, and with
    // LUCID's settings once more before each of them or at the end.
    const top = built.slice(0, built.indexOf("--append-system-prompt") + 2);
    const omp = {
      plain: reading([...top, ...rest]),
      own_at: Array.from({ length: rest.length + 1 }, (_, i) => reading([...top, ...rest.slice(0, i), "--config", ownSettings, ...rest.slice(i)])).join(""),
    };
    const args = fixed(built).map((a) => (a === APPENDED_POLICY ? "<appended policy>" : a));
    head ??= args;
    if (head.some((a, i) => a !== args[i])) throw new Error(`${JSON.stringify(passthru)}: other arguments before its own`);
    sessionArgv.push(code === 2 ? { passthru, refused: /does not take (.*)\. In omp itself/.exec(said)![1]!, tail: null } : { passthru, refused: null, omp, tail: args.slice(head.length) });
  }
  const rpc = [["--mode", "rpc"], ["--mode", "rpc", "--resume", "s1"], ["--mode", "rpc", "--config", "u.yml"], ["--mode", "rpc", "--resume", "s1", "--config", "u.yml"],
    ["--mode", "rpc", "--config=u.yml"], ["--mode", "rpc", "-e", "/x.ts"], ["--mode", "rpc", "--resume", "-e"], ["--mode", "rpc", "--resume"], ["--mode", "rpc", "--resume", ""],
    ["--mode", "rpc", "--no-ui"], ["--mode", "rpc", "--", "-e", "/x.ts"], ["--mode", "rpc", "--trusted-extension=/x.ts"], ["--mode", "rpc", "--resume", "s1", "--hook", "/x.ts"]]
    .map((passthru) => {
      const built: string[] = buildRpcArgs({ repo, passthru });
      // The panel's session takes no option of the caller, so here anything but "any" is a refusal.
      return { passthru, rust_must: reading(built) === "g" ? "any" : "refuse", args: fixed(built).map((a) => (a === APPENDED_POLICY ? "<appended policy>" : a)) };
    });
  const words = ["", "1", "on", "true", "TRUE", "On", " 1 ", "\t true\n", "0", "off", "false", "OFF", "False", " 0 ", "yes", "no", "2", "11", "00", "1 1", "1\u0085", "\ufeff1", "\u00a00", "\u2028off", "o\u0131n", "\u212aon"];
  const own = (flag: string) => [[], [flag], ["-p", "hi"], ["-p", flag, "hi", flag], ["--", flag], [flag, "--", flag], [`${flag}=1`], [flag.toUpperCase()], [` ${flag}`]];
  const flagCases = (name: string, flag: string) => [undefined, ...words].flatMap((word) => own(flag).map((passthru) => ({ env: word === undefined ? {} : { [name]: word }, passthru })));
  const kinds = { chat: chatSession({ codeGraph: false }), chat_code_graph: chatSession({ codeGraph: true }), lane: LANE_SESSION, side: SIDE_SESSION, terminal: TERMINAL_SESSION, agent: AGENT_SESSION };
  const parts = ["security_extension.ts", "mcp_result_gate.ts", "checkin_extension.ts", "commit_gate_extension.ts", "agent_tools_extension.ts", "convenience_extensions.ts", "vault_redact_extension.ts", "session_guard_extension.ts", "session_config.yml"];
  const starts = [];
  for (const [kind, k] of Object.entries(kinds)) {
    const lists = kind === "agent" ? [null, [], ["write", "task"], ["a,b"], ["write", ""]] : [null, ["write"]];
    for (const agentTools of lists) for (const missing of [[], ...parts.map((x) => [x]), [parts[0]!, parts[8]!], parts]) {
      const configs = ["/a.yml"];
      let args: string[] | null = null;
      let refused: string | null = null;
      try {
        args = sessionArgs({ ...k, repo: "/opt/lucid", configs, ...(agentTools ? { agentTools } : {}) }, (path) => !missing.some((gone) => path.endsWith(`/${gone}`)));
      } catch (e) { refused = (e as Error).message; }
      starts.push({ kind, agentTools, missing, configs, refused, args });
    }
  }
  const master = [];
  for (const hasMain of [false, true]) for (const creator of [false, true]) for (const codeGraph of [false, true]) {
    const s = cliMasterSession({ hasMain, creator, codeGraph });
    master.push({ hasMain, creator, codeGraph, protects: s.protects, convenience: s.convenience });
  }
  writeFileSync(join(here, "looser.json"), `${JSON.stringify({
    omp_no_value: [...Object.keys(BOOLEAN_FLAGS), ...Object.keys(OPTIONAL_FLAGS)],
    session_head: head,
    session_argv: sessionArgv,
    rpc,
    attended: flagCases("LUCID_ATTENDED", "--attended").map((c) => { const r = tuiAttended(c.env, c.passthru); return { ...c, attended: r.attended, rest: r.passthru }; }),
    engine: flagCases("LUCID_TUI_ENGINE", "--no-engine").map((c) => { const r = tuiEngineWanted(c.env, c.passthru); return { ...c, wanted: r.wanted, rest: r.passthru }; }),
    session: starts,
    master,
  })}\n`);
} finally {
  for (const dir of [scratch, join(here, ".bun")]) rmSync(dir, { recursive: true, force: true });
}
