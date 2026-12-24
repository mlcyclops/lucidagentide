// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/start_gate.ts - `lucid acp` and the browser panel's session: a prompt of the client reaches omp once
// omp's session has reported its extensions (P-GATE.2, ADR-0853; desktop/session_start.ts has the report).
//
// The client's lines go on to omp in order. Over ACP a `session/prompt` waits for the report of its session. In omp's RPC
// mode, which has one session, every command waits for that one. Without the report the client gets an error that names
// the missing part, and omp is ended. The limit for the report starts with the request that opens the session, and a
// request that omp does not answer within it ends the same way. omp's answers go to the client as they are, except the
// one that says a session did not start: the client reads LUCID's words for it.

import type { Readable, Writable } from "node:stream";
import { StringDecoder } from "node:string_decoder";
import { NOT_OPEN } from "../../desktop/acp.ts";
import { SESSION_START_MS, type SessionStart } from "../../desktop/session_start.ts";
import { GUARD } from "../omp/loaded_marks.ts";
import { protectionRefusal, refusalIn, REPAIR } from "../omp/protection_refusal.ts";

/** Where the client speaks to the launcher, and where it reads. */
export interface ClientIo { stdin: Readable; stdout: Writable; err: (s: string) => void }
export interface OmpIo { stdin: Writable; stdout: Readable; stderr: Readable; kill: () => void }

type Message = { id?: unknown; method?: unknown; type?: unknown; params?: { sessionId?: unknown }; result?: { sessionId?: unknown; id?: unknown }; error?: unknown } | null;
/** What a client may say in RPC mode while omp's session is still starting: these start no turn. */
const RPC_DURING_START = ["extension_ui_response", "set_ask_dialog"];
const OPENS = ["session/new", "session/fork", "session/load", "session/resume"];

/** Call `line` for each whole line of `from`, without its newline, and `end` with what is left. */
function eachLine(from: Readable, line: (s: string) => void, end: (rest: string) => void): void {
  const text = new StringDecoder("utf8");
  let rest = "";
  from.on("data", (d: Buffer) => {
    const lines = text.write(d).split("\n");
    lines[0] = rest + lines[0]!;
    rest = lines.pop()!;
    for (const l of lines) line(l);
  });
  from.on("end", () => end(rest + text.end()));
}

/** Connect `client` to `omp`. Returns what to call when omp has ended; it resolves when the client has all of omp's output. */
export function gateStart(omp: OmpIo, client: ClientIo, starts: SessionStart, limitMs = SESSION_START_MS): () => Promise<void> {
  let over = false, ended = false;
  const errText = new StringDecoder("utf8"), inText = new StringDecoder("utf8");
  omp.stderr.on("data", (d: Buffer) => { const s = starts.read(errText.write(d)); if (s) client.err(s); });
  omp.stdin.on("error", () => { /* omp is gone; its exit is handled by the launcher */ });

  const answer = (m: NonNullable<Message>, why: string): void => {
    client.stdout.write(`${JSON.stringify(typeof m.type !== "string"
      ? { jsonrpc: "2.0", id: m.id ?? null, error: { code: -32000, message: why } }
      : { id: m.id, type: "response", command: m.type, success: false, error: why })}\n`);
  };
  const refuse = (m: NonNullable<Message>, why: string): void => {
    if (over || ended) return; // omp ended by itself and said why
    over = true;
    client.err(`${why}\n`);
    answer(m, why);
    omp.kill();
  };

  /** The client's open requests for a session, by id: the session one names, when its limit ends, and what ends its wait. */
  type Opening = { named: string | null; until: number; timer?: ReturnType<typeof setTimeout>; dropped?: AbortController };
  const opening = new Map<unknown, Opening>();
  /** The sessions omp was asked for; the wait of one that is being loaded (undefined: its request failed); and when the
   *  limit of a new one ends. */
  const known = new Set<string>();
  const loading = new Map<string, Promise<string | null | undefined>>();
  const limits = new Map<string, number>();
  const fromOmp = (line: string): void => {
    if (over) return;
    if (opening.size > 0) {
      let m: Message = null;
      try { m = JSON.parse(line) as Message; } catch { /* not a message */ }
      if (m && typeof m === "object" && m.method === undefined && opening.has(m.id)) {
        const { named, until, timer, dropped } = opening.get(m.id)!;
        opening.delete(m.id);
        clearTimeout(timer);
        const id = m.result?.sessionId ?? m.result?.id;
        if (typeof id === "string") { known.add(id); if (named === null) limits.set(id, until); }
        if (m.error) {
          if (dropped) { dropped.abort(); starts.close(named!); } // the wait ends with its request
          if (named !== null && !starts.isOpen(named)) known.delete(named);
          const why = refusalIn(JSON.stringify(m.error));
          if (why) return refuse(m, why.slice(0, why.indexOf(REPAIR) + REPAIR.length));
        }
      }
    }
    if (!client.stdout.write(`${line}\n`)) {
      omp.stdout.pause();
      client.stdout.once("drain", () => omp.stdout.resume());
    }
  };
  const allRead = new Promise<void>((resolve) => eachLine(omp.stdout, fromOmp, (rest) => { if (!over && rest) client.stdout.write(rest); resolve(); }));

  let rpcStarted = false;
  /** May this message go to omp? */
  const pass = async (parsed: Message | Message[]): Promise<boolean> => {
    for (const m of [parsed].flat()) {
      if (!m || typeof m !== "object") continue;
      const id = typeof m.params?.sessionId === "string" ? m.params.sessionId : "";
      let why: string | null = null;
      if (typeof m.method === "string" && OPENS.includes(m.method)) {
        const named = /load|resume/.test(m.method) ? id : null;
        const o: Opening = { named, until: Date.now() + limitMs };
        opening.set(m.id, o);
        if (named === null) o.timer = setTimeout(() => refuse(m, protectionRefusal([GUARD], "silent")), limitMs);
        else {
          known.add(named);
          // A loaded session reports before its history is replayed, which may take longer than the limit.
          if (!starts.isOpen(named)) {
            const dropped = o.dropped = new AbortController();
            const wait = starts.confirm(named, o.until, dropped.signal).then((said) => {
              if (loading.get(named) === wait) loading.delete(named);
              if (dropped.signal.aborted) return undefined;
              if (said !== null) refuse(m, said);
              return said;
            });
            loading.set(named, wait);
          }
        }
      } else if (m.method === "session/prompt" && !starts.isOpen(id)) {
        if (!known.has(id)) { answer(m, NOT_OPEN); return false; }
        const load = loading.get(id);
        const said = load ? await load : await starts.confirm(id, limits.get(id) ?? Date.now() + limitMs);
        if (said === undefined) { answer(m, NOT_OPEN); return false; }
        if (load && said !== null) return false; // the request that loads it was given the reason
        why = said;
      } else if (m.method === "session/close") { starts.close(id); known.delete(id); limits.delete(id); }
      if (why === null && typeof m.type === "string" && !rpcStarted && !RPC_DURING_START.includes(m.type)) {
        why = await starts.confirm(null, Date.now() + limitMs);
        rpcStarted = why === null;
      }
      if (why !== null) { refuse(m, why); return false; }
    }
    return true;
  };
  /** One line of the client's. omp reads a line without the white space around it, so it is read, and sent, like that. */
  const take = async (raw: string): Promise<void> => {
    const line = raw.trim();
    if (!line || over) return;
    let parsed: Message | Message[];
    try { parsed = JSON.parse(line) as Message | Message[]; } catch { client.err("[lucid] a line that is not JSON was left out\n"); return; }
    if (await pass(parsed) && !over) omp.stdin.write(`${line}\n`);
  };

  let rest = "";
  let queue = Promise.resolve();
  const onData = (d: Buffer): void => {
    client.stdin.pause();
    queue = queue.then(async () => {
      const lines = (rest + inText.write(d)).split("\n");
      rest = lines.pop()!;
      for (const line of lines) await take(line);
      if (!over) client.stdin.resume();
    });
  };
  const onEnd = (): void => { queue = queue.then(async () => { await take(rest); if (!over) omp.stdin.end(); }); };
  client.stdin.on("data", onData);
  client.stdin.on("end", onEnd);
  return async () => {
    ended = true;
    for (const o of opening.values()) clearTimeout(o.timer);
    starts.end();
    client.stdin.off("data", onData).off("end", onEnd);
    client.stdin.pause();
    let timer: ReturnType<typeof setTimeout> | undefined;
    // A program omp started may hold its output open.
    await Promise.race([allRead, new Promise<void>((resolve) => { timer = setTimeout(resolve, 1000); })]);
    clearTimeout(timer);
    over = true;
    await new Promise<void>((resolve) => client.stdout.write("", () => resolve()));
  };
}
