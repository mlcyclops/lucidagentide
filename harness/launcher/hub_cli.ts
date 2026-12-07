// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.3 (ADR-0436): `lucid hub <args>`. Bare `lucid hub` launches the TUI; `--headless` runs the same
// hub with no terminal (an agent's or CI's hub); `--skill` prints the agent-facing skill doc; `--help`
// prints the usage; anything else is a control command (hub_tmux_verbs.ts) sent to the RUNNING hub
// through its discovery file. Contract for scripts: JSON on stdout + exit 0, or JSON
// {"error":code,"message"} on stderr + exit 1. No hub running is {"error":"no_hub"}. This path never
// loads pi-tui and never starts a hub.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { discoveryDir } from "../../desktop/engine_discovery.ts";
import { callHub, connectHub, type HubReply } from "./hub_control.ts";
import { HubOpError } from "./hub_spaces.ts";
import { HUB_USAGE, parseHubCommand } from "./hub_tmux_verbs.ts";

type Env = Readonly<Record<string, string | undefined>>;

const fail = (body: Record<string, unknown>): number => {
  process.stderr.write(JSON.stringify(body) + "\n");
  return 1;
};

/** `lucid cockpit --help` (`lucid hub` is its alias, ADR-0750). The last line points at Herd, the optional add-on (ADR-0541). */
export const HUB_HELP =
  "lucid cockpit            Cockpit, the terminal view over the running engine; q quits (an engine it spawned exits too)\n" +
  "lucid cockpit --headless the same Cockpit with no terminal, for agents and CI\n" +
  "lucid cockpit --skill    print the agent guide\n" +
  "lucid hub ...            the same command (alias, kept for scripts)\n" +
  `${HUB_USAGE}\n` +
  "A Cockpit that outlives its terminal (detach, reattach, named instances) is Herd, an optional free add-on: install it in the IDE (Plugins, Free, Herd), then run `lucid herd`.\n";

export async function runHub(argv: readonly string[], env: Env, repoRoot: string): Promise<number> {
  if (argv.length === 0 || (argv.length === 1 && argv[0] === "--headless")) {
    // Dynamic on purpose: the control CLI must not load pi-tui (or start anything) to send one command.
    const { runHubCli } = await import("./hub_tui.ts");
    return runHubCli(env, { headless: argv[0] === "--headless" });
  }
  if (argv.length === 1 && (argv[0] === "--help" || argv[0] === "-h")) {
    process.stdout.write(HUB_HELP);
    return 0;
  }
  if (argv.length === 1 && argv[0] === "--skill") {
    // Another increment authors skills/lucid-hub/SKILL.md; until it lands this is a one-line pointer.
    let doc: string;
    try { doc = readFileSync(join(repoRoot, "skills", "lucid-hub", "SKILL.md"), "utf8"); }
    catch { doc = "lucid cockpit skill: not installed yet; run `lucid cockpit status` or see docs/TUI.md (control plane) and DECISIONS.md ADR-0436.\n"; }
    process.stdout.write(doc.endsWith("\n") ? doc : `${doc}\n`);
    return 0;
  }
  try {
    parseHubCommand(argv); // usage errors answer locally, hub or no hub
  } catch (e) {
    if (e instanceof HubOpError) return fail({ error: e.code, message: e.message });
    throw e;
  }
  const hub = await connectHub(discoveryDir(env));
  if (!hub) return fail({ error: "no_hub", message: "no running Cockpit answered the handshake (start one with `lucid cockpit` or `lucid cockpit --headless`)" });
  let r: HubReply;
  try { r = await callHub(hub, argv); }
  catch (e) { return fail({ error: "hub_unreachable", message: e instanceof Error ? e.message : String(e) }); }
  if (r.status !== 200 || r.body.ok !== true) return fail(r.body);
  process.stdout.write(JSON.stringify(r.body.data, null, 2) + "\n");
  return 0;
}
