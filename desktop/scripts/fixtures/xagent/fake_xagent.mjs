// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fixtures/xagent/fake_xagent.mjs - P-XCLI.1 (ADR-0791): a tiny stdio ACP responder standing in for
// a third-party agent (Claude Code's claude-agent-acp, `gemini --acp`, codex-acp) in tests and the demo. Runs under
// Bun or Node. stdout is ACP JSON-RPC only.
//
// Every prompt streams a thought, a plan, one read tool call (inside its session cwd) and a reply:
//   Echo: <prompt> | cwd=<process cwd> | env=<clean | leaked:NAMES> [| permission=<outcome>] [| fs=<outcome>]
// `env` names every variable a gate-less agent must never receive (LUCID_*, OMP_*, PI_*, *_API_KEY, *_TOKEN,
// *SECRET*, proxies). Markers in the prompt:
//   [ask]      ask to edit notes.txt inside the session cwd (allow_once, allow_always, reject_once)
//   [outside]  ask to edit a file OUTSIDE the session cwd
//   [fs]       call the client's fs/read_text_file (a client that offers no file system refuses it)
//   [hang]     do not answer until session/cancel arrives, then stop with "cancelled"
// Argument `--need-auth`: session/new fails with ACP's auth_required error (-32000, "Authentication required").
// Argument `--session-id=<id>`: the session id session/new reports (default xagent-session-1); P-TERM.2 (ADR-0801)
// uses it to prove an id that is not a plain token never reaches a command line.

import { join, parse } from "node:path";

const NEED_AUTH = process.argv.includes("--need-auth");
const SESSION_ID = process.argv.find((a) => a.startsWith("--session-id="))?.slice("--session-id=".length) || "xagent-session-1";
const LEAK = /^(LUCID_|OMP_|PI_)|_API_KEY$|_TOKEN$|SECRET|^HTTPS?_PROXY$/i;
let session = null;
let nextId = 9000;
const pending = new Map();
let cancelWaiter = null;

const write = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const update = (u) => write({ jsonrpc: "2.0", method: "session/update", params: { sessionId: session.id, update: u } });
const request = (method, params) => new Promise((res) => { const id = nextId++; pending.set(id, res); write({ jsonrpc: "2.0", id, method, params }); });
const outcomeOf = (msg) => (msg.error ? `error:${msg.error.message}` : msg.result?.outcome?.outcome === "selected" ? `selected:${msg.result.outcome.optionId}` : String(msg.result?.outcome?.outcome ?? "none"));

function promptText(prompt) {
  return Array.isArray(prompt) ? prompt.filter((b) => b?.type === "text").map((b) => b.text).join("") : "";
}

async function turn(text) {
  update({ sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "Reading the task." } });
  update({ sessionUpdate: "plan", entries: [{ content: "Answer the prompt", priority: "high", status: "in_progress" }] });
  update({ sessionUpdate: "tool_call", toolCallId: "read-1", title: "Read README.md", kind: "read", status: "pending", locations: [{ path: join(session.cwd, "README.md") }] });
  update({ sessionUpdate: "tool_call_update", toolCallId: "read-1", status: "completed" });
  const extra = [];
  const options = [{ optionId: "allow", name: "Allow", kind: "allow_once" }, { optionId: "always", name: "Always allow", kind: "allow_always" }, { optionId: "reject", name: "Reject", kind: "reject_once" }];
  if (text.includes("[ask]")) {
    const r = await request("session/request_permission", { sessionId: session.id, toolCall: { toolCallId: "edit-1", title: "Edit notes.txt", kind: "edit", locations: [{ path: join(session.cwd, "notes.txt") }] }, options });
    extra.push(`permission=${outcomeOf(r)}`);
  }
  if (text.includes("[outside]")) {
    const outside = join(parse(session.cwd).root, "lucid-xagent-outside", "notes.txt");
    const r = await request("session/request_permission", { sessionId: session.id, toolCall: { toolCallId: "edit-2", title: "Edit a file outside", kind: "edit", locations: [{ path: outside }] }, options });
    extra.push(`permission=${outcomeOf(r)}`);
  }
  if (text.includes("[fs]")) {
    const r = await request("fs/read_text_file", { sessionId: session.id, path: join(session.cwd, "README.md") });
    extra.push(`fs=${r.error ? "refused" : "read"}`);
  }
  if (text.includes("[hang]")) {
    await new Promise((res) => { cancelWaiter = res; });
    return "cancelled";
  }
  const leaked = Object.keys(process.env).filter((k) => LEAK.test(k)).sort();
  const parts = [`Echo: ${text}`, `cwd=${process.cwd()}`, `env=${leaked.length ? `leaked:${leaked.join(",")}` : "clean"}`, ...extra];
  update({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: parts.join(" | ") } });
  update({ sessionUpdate: "plan", entries: [{ content: "Answer the prompt", priority: "high", status: "completed" }] });
  return "end_turn";
}

async function handle(msg) {
  if (msg.id !== undefined && !msg.method) { pending.get(msg.id)?.(msg); pending.delete(msg.id); return; }
  const reply = (result) => write({ jsonrpc: "2.0", id: msg.id, result });
  const fail = (code, message) => write({ jsonrpc: "2.0", id: msg.id, error: { code, message } });
  switch (msg.method) {
    case "initialize":
      return reply({ protocolVersion: 1, agentCapabilities: { loadSession: false, promptCapabilities: { image: false, audio: false, embeddedContext: false } }, authMethods: [] });
    case "session/new":
      if (NEED_AUTH) return fail(-32000, "Authentication required");
      session = { id: SESSION_ID, cwd: String(msg.params?.cwd ?? "") };
      return reply({ sessionId: session.id });
    case "session/prompt":
      if (!session || msg.params?.sessionId !== session.id) return fail(-32602, "unknown session");
      return reply({ stopReason: await turn(promptText(msg.params.prompt)) });
    case "session/cancel":
      cancelWaiter?.();
      cancelWaiter = null;
      return;
    default:
      if (msg.id !== undefined) fail(-32601, `method not found: ${msg.method}`);
  }
}

let buf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  buf += chunk;
  let nl;
  while ((nl = buf.indexOf("\n")) >= 0) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    let msg;
    try { msg = JSON.parse(line); } catch { continue; }
    void handle(msg);
  }
});
process.stdin.on("end", () => process.exit(0));
process.stderr.write("[fake-xagent] ready\n");
