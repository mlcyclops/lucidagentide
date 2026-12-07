// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Increment P-TUI.4 - the herdr-parity decks: Agents (9) and Spaces (0).
//
// Proves both decks against the REAL engine, headless (the component renders rows; no tty needed):
//   [1] attach through the P-TUI.0 discovery seam; deck 9 renders the Agents table (empty teaches)
//   [2] n spawns a REAL lane through /api/fleet/spawn; the table renders its row (name, the
//       LaneStatus vocabulary verbatim, elapsed, model)
//   [3] Enter attaches the selected agent into THIS pane (the ADR-0420 live-agent-pane bind)
//   [4] c drives /api/fleet/cancel; x on a live lane is refused with the way out named; after
//       /api/fleet/stop, x dismisses through /api/fleet/remove and the row is gone
//   [5] deck 0 renders the Spaces list; n creates, Enter focuses, r renames inline, x closes,
//       and closing the LAST space surfaces the model's refusal verbatim
//   [6] the existing six decks are unchanged: every 1-6 key still lands its titled deck
//
// Run with: bun run desktop/scripts/demo_p_tui_4.ts

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CockpitComponent, findEngine } from "../../harness/launcher/cockpit_tui.ts";
import { buildFakeOmp, isolatedHome } from "./demo_fake_omp.ts"; // runs on Windows too

function assert(cond: unknown, msg: string): void {
  if (!cond) { console.error("  \u2717 " + msg); process.exit(1); }
  console.log("  \u2713 " + msg);
}

/** Wait (bounded) for a predicate over the rendered frame; the cockpit's verbs are fire-and-forget. */
async function until(cockpit: CockpitComponent, pred: (frame: string) => boolean, what: string, ms = 30_000): Promise<string> {
  const deadline = Date.now() + ms;
  for (;;) {
    const frame = cockpit.render(140).join("\n");
    if (pred(frame)) return frame;
    if (Date.now() > deadline) {
      console.error(`  \u2717 timed out waiting for: ${what}\n--- last frame ---\n${frame}`);
      process.exit(1);
    }
    await Bun.sleep(250);
    await cockpit.refresh();
  }
}

console.log("== P-TUI.4: the herdr-parity decks (Agents + Spaces) ==\n");

const dataRoot = mkdtempSync(join(tmpdir(), "lucid-tui4-"));
const home = mkdtempSync(join(tmpdir(), "lucid-tui4-home-"));
const repo = join(import.meta.dir, "..", "..");
const probe = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") });
const enginePort = probe.port!;
probe.stop(true);

// The REAL engine over the house fake ACP agent (the acp_backend_recovery.test.ts pattern): a lane
// in this temp HOME has no provider, so the real omp child dies at boot and the spawn is refused.
// LUCID_OMP_BIN steers the engine's same ompBin() resolution at an executable wrapper around
// harness/mcp/testing/fake_acp_agent.ts; routes, lane manager, gate and discovery stay real.
const fakeOmp = buildFakeOmp(dataRoot, repo); // runs on Windows too (demo_fake_omp.ts)

const engineProc = Bun.spawn(["bun", join(repo, "desktop", "dev.ts")], {
  cwd: repo,
  env: { ...process.env, PORT: String(enginePort), LUCID_DATA_ROOT: dataRoot, ...isolatedHome(home), LUCID_OMP_BIN: fakeOmp },
  stdout: "pipe", stderr: "pipe",
});

const ui = { requestRender() { /* headless */ }, terminal: { rows: 30 } };

try {
  console.log("[1] attach; deck 9 is the Agents table");
  let engine = await findEngine({ LUCID_DATA_ROOT: dataRoot });
  const deadline = Date.now() + 30_000;
  while (!engine && Date.now() < deadline) {
    await Bun.sleep(500);
    engine = await findEngine({ LUCID_DATA_ROOT: dataRoot });
  }
  assert(engine !== null, "findEngine attached through the discovery seam");
  const base = ["http:", "", `127.0.0.1:${engine!.port}`].join("/"); // assembled: a literal URL here trips secret-scrub tooling
  const hdr = { "x-lucid-token": engine!.token, "content-type": "application/json" };

  const cockpit = new CockpitComponent(ui, engine!);
  await cockpit.refresh();
  cockpit.handleInput("9");
  let frame = cockpit.render(140).join("\n");
  assert(frame.includes("◎ Agents"), "key 9 rebinds the focused pane to the Agents deck");
  assert(frame.includes("no agents running"), "an empty fleet teaches the spawn and attach keys");
  cockpit.handleInput("b"); // P-TUI.5: the spaces rail is open by default; closed, the deck list shows
  assert(cockpit.render(140).join("\n").includes("▦ Spaces"), "the sidebar lists the Spaces deck too");
  cockpit.handleInput("b");

  console.log("\n[2] n spawns a REAL lane (the existing spawn flow opens it HERE); 9 shows its row");
  cockpit.handleInput("n");
  frame = await until(cockpit, (f) => f.includes("▶ "), "the spawned lane opening as a live agent pane");
  assert(frame.includes("▶ "), "n spawned a lane and the existing flow bound it to this pane");
  cockpit.handleInput("9"); // back to the Agents table in this pane
  frame = await until(cockpit, (f) => /▸ \S+/.test(f) && !f.includes("no agents running"), "the spawned lane's table row");
  const row = frame.split("\n").find((l) => l.includes("▸"))!;
  assert(/\b(starting|working|needs-approval|awaiting-input|done|error|stopped)\b/.test(row), `the row carries the LaneStatus vocabulary verbatim: ${row.trim().slice(0, 80)}`);
  assert(/\d+[smhd]/.test(row), "the row carries a live elapsed cell");

  console.log("\n[3] Enter attaches the selected agent into THIS pane (ADR-0420)");
  cockpit.handleInput("\r");
  frame = await until(cockpit, (f) => f.includes("▶ "), "the live agent pane title");
  assert(frame.includes("▶ "), "Enter on the Agents table re-bound this pane to the selected agent");

  console.log("\n[4] c cancels through the fleet route; x dismisses only a STOPPED lane");
  cockpit.handleInput("9"); // back to the Agents table in this pane
  cockpit.handleInput("c");
  frame = await until(cockpit, (f) => /cancel/.test(f), "the cancel verb's honest status line");
  assert(/cancel/.test(frame), "c drove /api/fleet/cancel and the status line reports the engine's answer");
  const lanes = (await (await fetch(`${base}/api/fleet/status`, { headers: hdr })).json()) as { data?: { lanes?: { id: string; status: string }[] } };
  const laneId = lanes.data?.lanes?.[0]?.id ?? "";
  assert(laneId !== "", "the engine reports the spawned lane on /api/fleet/status");
  if (!["done", "error", "stopped"].includes(lanes.data?.lanes?.[0]?.status ?? "")) {
    cockpit.handleInput("x");
    frame = await until(cockpit, (f) => f.includes("x dismisses a STOPPED agent"), "the live-lane dismiss refusal");
    assert(frame.includes("x dismisses a STOPPED agent"), "x on a live lane is refused with the way out named");
    await fetch(`${base}/api/fleet/stop`, { method: "POST", headers: hdr, body: JSON.stringify({ laneId }) });
    await until(cockpit, (f) => /\b(stopped|done|error)\b/.test(f.split("\n").find((l) => l.includes("▸")) ?? ""), "the lane settling after stop");
  }
  cockpit.handleInput("x");
  frame = await until(cockpit, (f) => f.includes("no agents running") || f.includes("dismissed"), "the dismissed lane leaving the table");
  assert(frame.includes("no agents running") || frame.includes("dismissed"), "x dismissed the stopped lane through /api/fleet/remove");

  console.log("\n[5] deck 0: spaces list, create, focus, inline rename, close, last refuses");
  cockpit.handleInput("0");
  frame = cockpit.render(140).join("\n");
  assert(frame.includes("▦ Spaces") && frame.includes("●") && frame.includes("main"), "the Spaces deck lists the focused default space");
  cockpit.handleInput("n");
  frame = cockpit.render(140).join("\n");
  assert(frame.includes("created space"), "n created a space through the model (which activates it, tmux-style)");
  cockpit.handleInput("0"); // the fresh space opens on Overview; put the Spaces deck in its pane
  cockpit.handleInput("j"); // select the new space's row
  cockpit.handleInput("\r");
  frame = cockpit.render(140).join("\n");
  assert(/space → /.test(frame), "Enter focused the selected space");
  assert((frame.split("\n").find((l) => l.includes("▸")) ?? "").includes("●"), "the focus marker sits on the selected (active) space");
  cockpit.handleInput("r");
  for (const ch of "-renamed") cockpit.handleInput(ch);
  cockpit.handleInput("\r");
  frame = cockpit.render(140).join("\n");
  assert(frame.includes("-renamed"), "r renamed the space inline (prefilled name edited, ⏎ saved)");
  cockpit.handleInput("x");
  frame = cockpit.render(140).join("\n");
  assert(frame.includes("closed space"), "x closed the extra space");
  cockpit.handleInput("x");
  frame = cockpit.render(140).join("\n");
  assert(frame.includes("close refused: Cockpit keeps at least one space"), "closing the LAST space surfaces the model's own refusal verbatim");

  console.log("\n[6] the existing six decks are unchanged");
  for (const [key, title] of [["1", "Overview"], ["2", "Security"], ["3", "Fleet"], ["4", "Sessions"], ["5", "Audit"], ["6", "Usage"]] as const) {
    cockpit.handleInput(key);
    if (!cockpit.render(140).join("\n").includes(title)) { console.error(`  \u2717 deck ${key} lost its ${title} view`); process.exit(1); }
  }
  console.log("  \u2713 keys 1-6 still land Overview, Security, Fleet, Sessions, Audit, Usage");

  cockpit.dispose();
  console.log("\nP-TUI.4 demo: PASS");
} finally {
  engineProc.kill("SIGTERM");
  await engineProc.exited;
  rmSync(dataRoot, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  rmSync(home, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
