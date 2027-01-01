// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/testing/fake_acp_steps.ts
//
// FAKE_ACP_MODE=steps for fake_acp_agent.ts: an omp whose behaviour is a list of steps per prompt, for tests that run
// the same script against two clients and compare what each of them sent (native/crates/lucid-models/diff).
//
// FAKE_ACP_STEPS names a JSON file (`StepScript`). Every process appends one line for its start and one for every
// message it receives to FAKE_ACP_TRACE. A process started with --append-system-prompt is the chat, any other is the
// side process. The side process follows `agent` and `prompts`; the chat follows `prompts` with `chat`, else it
// answers "from the chat".

import { appendFileSync, existsSync, readFileSync, writeSync } from "node:fs";
import { reportStarted } from "./fake_started.ts";
import { join } from "node:path";

export type Step =
  | { chunk: string }                      // one piece of the answer
  | { cut: string }                        // one piece whose line reaches the client in two writes, cut inside its last character
  | { thought: string }                    // thinking, which is not part of the answer
  | { think: number }                      // thinking every so many milliseconds, until canceled
  | { line: string }                       // this line as it is, JSON or not
  | { flood: number; size: number }        // that many pieces of `size` letters
  | { pause: number }                      // milliseconds
  | { until: string }                      // until the next message with this method
  | { say: string } | { hear: string }     // one prompt waits for another
  | { file: string }                       // until the client's side has made this file in FAKE_ACP_DIR
  | { ask: string }                        // ask permission for this title and wait for the reply
  | { update: Record<string, unknown> }    // any other session update
  | { notify: string }                     // a notification of this method about the session
  | { permission: Record<string, unknown>; together?: true; session?: string; offer?: unknown[] } // ask permission for this tool call, with omp's four options
  | { form: string; options: string[]; together?: true; session?: string }    // ask by a form with one choice, the other way omp asks
  | { stop: string }                       // end the turn for this reason
  | { exit: number }
  | { warn: string; part?: true }          // this line on stderr; `part`: only its begin
  | { error: string }                      // refuse the prompt
  | { deaf: true }                         // from here on Stop is not heard: it only fires `until`
  | { hang: true };                        // never reply, unless canceled

export interface StepScript {
  /** The chat process follows the steps too, by the end of its prompt. */
  chat?: boolean;
  agent?: { initialize?: "hang" | "exit"; new?: "hang" | "no_id" | "as_id" | "own_id" | "error"; refuse?: string[]; settle_model?: "hang" };
  /** The models the chat offers, the first one set. It does not switch to those in `refuse`. */
  models?: { offered: string[]; refuse?: string[] };
  /** The modes and commands the chat has, as omp names them. It does not take the modes in `refuse`. */
  modes?: { offered: string[]; refuse?: string[] };
  commands?: Record<string, unknown>[];
  /** What session/load sends before its answer; "error" refuses it, "gone" refuses session/resume too, as omp does for a
   *  session it does not have. Unset: it answers {}. */
  load?: Step[] | "error" | "gone";
  /** Steps by the user's part of the prompt (what follows the first blank line). */
  prompts: Record<string, Step[]>;
}

interface Message { id?: number | string; method?: string; params?: Record<string, unknown>; result?: unknown; error?: unknown }

const OPTIONS = [
  { optionId: "allow_once", name: "Allow once", kind: "allow_once" },
  { optionId: "allow_always", name: "Always allow", kind: "allow_always" },
  { optionId: "reject_once", name: "Reject", kind: "reject_once" },
  { optionId: "reject_always", name: "Always reject", kind: "reject_always" },
];

const line = (o: unknown): string => JSON.stringify({ jsonrpc: "2.0", ...(o as object) }) + "\n";
function put(data: string | Uint8Array): void {
  let bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
  // Synchronous, so a piece is in the pipe before the process exits.
  while (bytes.length) {
    try { bytes = bytes.subarray(writeSync(1, bytes)); }
    catch (e) { if ((e as NodeJS.ErrnoException).code !== "EAGAIN") throw e; Bun.sleepSync(1); }
  }
}

export function stepsAgent(): (msg: Message) => Promise<void> {
  const script = JSON.parse(readFileSync(process.env.FAKE_ACP_STEPS!, "utf8")) as StepScript;
  const side = !process.argv.some((a) => a.startsWith("--append-system-prompt"));
  const agent = side ? script.agent ?? {} : {};
  const trace = (o: object): void => appendFileSync(process.env.FAKE_ACP_TRACE!, JSON.stringify({ pid: process.pid, side, ...o }) + "\n");
  const env = Object.fromEntries(["LUCID_MODEL", "LUCID_IDENTITY", "LUCID_IDENTITY_SOURCE", "LUCID_REPO", "LUCID_JUDGE_LOCAL_PROVIDERS", "LUCID_JUDGE_BANS", "LUCID_VAULT_REDACT_NAMES"].map((k) => [k, process.env[k] ?? null]));
  trace({ start: { args: process.argv.slice(2), cwd: process.cwd(), env } });

  const waiting: { event: string; go: () => void }[] = [];
  const said = new Set<string>();
  const running = new Map<string, { id: Message["id"]; canceled: boolean; deaf?: true }>();
  let model = side ? undefined : script.models?.offered[0];
  let mode = "default";
  const config = (): object => (model === undefined ? {} : { configOptions: [{ id: "model", currentValue: model, options: script.models!.offered.map((value) => ({ value, name: value })) }] });
  const modes = (): object => (side || !script.modes ? {} : { modes: { availableModes: script.modes.offered.map((id) => ({ id, name: id })), currentModeId: mode } });
  const commands = (sessionId: string): void => { if (!side && script.commands) put(update(sessionId, { sessionUpdate: "available_commands_update", availableCommands: script.commands })); };
  let sessions = 0;
  let asks = 0;
  const next = (event: string): Promise<void> => { const { promise, resolve } = Promise.withResolvers<void>(); waiting.push({ event, go: resolve }); return promise; };
  const fire = (event: string): void => {
    for (const w of waiting.filter((w) => w.event === event)) { waiting.splice(waiting.indexOf(w), 1); w.go(); }
  };
  const update = (sessionId: string, u: object): string => line({ method: "session/update", params: { sessionId, update: u } });
  const piece = (sessionId: string, text: string): string => update(sessionId, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });

  async function step(s: Step, sid: string): Promise<"end" | void> {
    if ("chunk" in s) put(piece(sid, s.chunk));
    else if ("thought" in s) put(update(sid, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: s.thought } }));
    else if ("think" in s) while (!running.get(sid)?.canceled) { put(update(sid, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "hm" } })); await Bun.sleep(s.think); }
    else if ("line" in s) put(s.line + "\n");
    else if ("cut" in s) {
      const bytes = new TextEncoder().encode(piece(sid, s.cut));
      const at = bytes.findLastIndex((b) => b >= 0x80); // inside the last character that needs more than one byte
      put(bytes.subarray(0, at));
      await Bun.sleep(150); // two reads for the client; nothing is decided by it
      put(bytes.subarray(at));
    } else if ("flood" in s) for (let i = 0; i < s.flood; i++) put(piece(sid, "x".repeat(s.size)));
    else if ("pause" in s) await Bun.sleep(s.pause);
    else if ("until" in s) await next(s.until);
    else if ("say" in s) { said.add(s.say); fire(`say ${s.say}`); }
    else if ("hear" in s) { if (!said.has(s.hear)) await next(`say ${s.hear}`); }
    else if ("file" in s) while (!existsSync(join(process.env.FAKE_ACP_DIR!, s.file))) await Bun.sleep(10);
    else if ("ask" in s) {
      const id = `ask-${++asks}`;
      const answered = next(`reply ${id}`);
      put(line({ id, method: "session/request_permission", params: { sessionId: sid, toolCall: { title: s.ask, kind: "execute" }, options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }] } }));
      await answered;
    } else if ("permission" in s || "form" in s) {
      const id = `ask-${++asks}`;
      const answered = next(`reply ${id}`);
      if ("form" in s) put(line({ id, method: "elicitation/create", params: { mode: "form", sessionId: s.session ?? sid, message: s.form, requestedSchema: { type: "object", properties: { value: { type: "string", enum: s.options } }, required: ["value"] } } }));
      else put(line({ id, method: "session/request_permission", params: { sessionId: s.session ?? sid, toolCall: s.permission, options: s.offer ?? OPTIONS } }));
      if (!("together" in s)) await answered;
    } else if ("deaf" in s) { const r = running.get(sid); if (r) r.deaf = true; }
    else if ("update" in s) put(update(sid, s.update));
    else if ("notify" in s) put(line({ method: s.notify, params: { sessionId: sid } }));
    else if ("exit" in s) process.exit(s.exit);
    else if ("warn" in s) process.stderr.write(s.part ? s.warn : s.warn + "\n");
    else if ("error" in s) { const r = running.get(sid); if (r && !r.canceled) put(line({ id: r.id, error: { code: -32603, message: s.error } })); return "end"; }
    else if ("hang" in s) { await next("never"); }
  }

  return async (msg) => {
    if (msg.method === undefined) { trace({ reply: msg.result === undefined ? { error: msg.error } : { result: msg.result } }); fire(`reply ${msg.id}`); return; }
    trace({ method: msg.method, params: msg.params });
    fire(msg.method);
    const sid = String(msg.params?.sessionId ?? "");
    const ok = (result: unknown): void => put(line({ id: msg.id, result }));
    switch (msg.method) {
      case "initialize":
        if (agent.initialize === "exit") { process.stderr.write("no model catalog\n"); process.exit(3); }
        if (agent.initialize !== "hang") ok({ protocolVersion: 1, agentCapabilities: {} });
        return;
      case "session/new":
        if (agent.new === "error") { put(line({ id: msg.id, error: { code: -32603, message: "no session" } })); return; }
        if (agent.new === "hang") return;
        if (agent.new === "no_id") { ok({}); return; }
        sessions++;
        const made = `s${sessions}${script.agent?.new === "own_id" ? `-${process.pid}` : ""}`;
        reportStarted(made);
        mode = "default";
        ok({ [agent.new === "as_id" ? "id" : "sessionId"]: made, ...config(), ...modes() });
        commands(made);
        return;
      case "session/set_mode":
        if (script.modes?.refuse?.includes(String(msg.params?.modeId))) { put(line({ id: msg.id, error: { code: -32603, message: "Unsupported ACP mode" } })); return; }
        mode = String(msg.params?.modeId);
        ok({});
        return;
      case "session/set_config_option":
        if (agent.settle_model === "hang") return;
        if ((side ? agent.refuse : script.models?.refuse)?.includes(String(msg.params?.value))) { put(line({ id: msg.id, error: { code: -32603, message: "Unknown ACP model" } })); return; }
        if (model !== undefined) model = String(msg.params?.value);
        ok(config());
        return;
      case "session/resume":
        if (script.load === "gone") { put(line({ id: msg.id, error: { code: -32603, message: `Session not found: ${sid}` } })); return; }
        reportStarted(sid);
        ok(script.modes ? { ...config(), ...modes() } : {});
        return;
      case "session/load":
        if (script.load === "gone") { put(line({ id: msg.id, error: { code: -32603, message: `Session not found: ${sid}` } })); return; }
        if (script.load === "error") { put(line({ id: msg.id, error: { code: -32603, message: "no such session" } })); return; }
        reportStarted(sid);
        for (const s of script.load ?? []) await step(s, sid);
        ok(script.modes ? { ...config(), ...modes() } : {});
        commands(sid);
        return;
      case "session/cancel": {
        const r = running.get(sid);
        if (r && !r.canceled && !r.deaf) { r.canceled = true; put(line({ id: r.id, result: { stopReason: "cancelled" } })); }
        return;
      }
      case "session/prompt": {
        const text = (msg.params?.prompt as { text?: string }[])[0]?.text ?? "";
        const run = { id: msg.id, canceled: false };
        running.set(sid, run);
        const unknown: Step[] = [{ error: "no steps for this prompt" }];
        const steps = side ? script.prompts[text.slice(text.indexOf("\n\n") + 2)] ?? unknown
          : script.chat ? Object.entries(script.prompts).find(([end]) => text.endsWith(end))?.[1] ?? unknown : [{ chunk: "from the chat" }];
        let reason = "end_turn";
        for (const s of steps) {
          if (run.canceled) return;
          if ("stop" in s) reason = s.stop;
          else if ((await step(s, sid)) === "end") return;
        }
        if (!run.canceled) ok({ stopReason: reason });
        return;
      }
      default:
        if (msg.id !== undefined) ok({});
    }
  };
}
