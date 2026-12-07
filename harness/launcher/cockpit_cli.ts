// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.3 (ADR-0436): `lucid cockpit <args>`. Bare `lucid cockpit` launches the TUI; `--headless` runs the same
// cockpit with no terminal (an agent's or CI's cockpit); `--skill` prints the agent-facing skill doc; `--help`
// prints the usage; anything else is a control command (cockpit_tmux_verbs.ts) sent to the RUNNING cockpit
// through its discovery file. Contract for scripts: JSON on stdout + exit 0, or JSON
// {"error":code,"message"} on stderr + exit 1. No cockpit running is {"error":"no_cockpit"}. This path never
// loads pi-tui and never starts a cockpit.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { discoveryDir } from "../../desktop/engine_discovery.ts";
import { callCockpit, connectCockpit, type CockpitReply } from "./cockpit_control.ts";
import { CockpitOpError } from "./cockpit_spaces.ts";
import { COCKPIT_USAGE, parseCockpitCommand } from "./cockpit_tmux_verbs.ts";

type Env = Readonly<Record<string, string | undefined>>;

const fail = (body: Record<string, unknown>): number => {
  process.stderr.write(JSON.stringify(body) + "\n");
  return 1;
};

/** `lucid cockpit --help` (ADR-0750). The last line points at Herd, the optional add-on (ADR-0541). */
export const COCKPIT_HELP =
  "lucid cockpit            Cockpit, the terminal view over the running engine; q quits (an engine it spawned exits too)\n" +
  "lucid cockpit --headless the same Cockpit with no terminal, for agents and CI\n" +
  "lucid cockpit --skill    print the agent guide\n" +
  `${COCKPIT_USAGE}\n` +
  "A Cockpit that outlives its terminal (detach, reattach, named instances) is Herd, an optional free add-on: install it in the IDE (Plugins, Free, Herd), then run `lucid herd`.\n";

export async function runCockpit(argv: readonly string[], env: Env, repoRoot: string): Promise<number> {
  if (argv.length === 0 || (argv.length === 1 && argv[0] === "--headless")) {
    // Dynamic on purpose: the control CLI must not load pi-tui (or start anything) to send one command.
    const { runCockpitCli } = await import("./cockpit_tui.ts");
    return runCockpitCli(env, { headless: argv[0] === "--headless" });
  }
  if (argv.length === 1 && (argv[0] === "--help" || argv[0] === "-h")) {
    process.stdout.write(COCKPIT_HELP);
    return 0;
  }
  if (argv.length === 1 && argv[0] === "--skill") {
    // Another increment authors skills/lucid-cockpit/SKILL.md; until it lands this is a one-line pointer.
    let doc: string;
    try { doc = readFileSync(join(repoRoot, "skills", "lucid-cockpit", "SKILL.md"), "utf8"); }
    catch { doc = "lucid cockpit skill: not installed yet; run `lucid cockpit status` or see docs/TUI.md (control plane) and DECISIONS.md ADR-0436.\n"; }
    process.stdout.write(doc.endsWith("\n") ? doc : `${doc}\n`);
    return 0;
  }
  try {
    parseCockpitCommand(argv); // usage errors answer locally, cockpit or no cockpit
  } catch (e) {
    if (e instanceof CockpitOpError) return fail({ error: e.code, message: e.message });
    throw e;
  }
  const cockpit = await connectCockpit(discoveryDir(env));
  if (!cockpit) return fail({ error: "no_cockpit", message: "no running Cockpit answered the handshake (start one with `lucid cockpit` or `lucid cockpit --headless`)" });
  let r: CockpitReply;
  try { r = await callCockpit(cockpit, argv); }
  catch (e) { return fail({ error: "cockpit_unreachable", message: e instanceof Error ? e.message : String(e) }); }
  if (r.status !== 200 || r.body.ok !== true) return fail(r.body);
  process.stdout.write(JSON.stringify(r.body.data, null, 2) + "\n");
  return 0;
}
