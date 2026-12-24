// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/testing/fake_rpc.ts - a stand-in for omp's RPC mode, as far as a built agent's run uses it
// (desktop/agent_run.ts).

import { reportStarted } from "./fake_started.ts";

/** Answer a run of a built agent: its task gets `text`. Ends with its input. */
export function answerRpc(text: string): void {
  const session = "fake-rpc-session";
  const data: Record<string, object> = { get_state: { sessionId: session }, get_last_assistant_text: { text } };
  const say = (o: object): void => { process.stdout.write(`${JSON.stringify(o)}\n`); };
  let rest = "";
  reportStarted(session);
  process.stdin.setEncoding("utf8");
  process.stdin.on("data", (chunk: string) => {
    const lines = (rest + chunk).split("\n");
    rest = lines.pop()!;
    for (const line of lines) {
      const { id, type } = JSON.parse(line) as { id: string; type: string };
      say({ id, type: "response", command: type, success: true, data: data[type] });
      if (type === "prompt") say({ id, type: "prompt_result", agentInvoked: true, status: "completed", sessionSettled: true });
    }
  });
  process.stdin.on("end", () => process.exit(0));
}
