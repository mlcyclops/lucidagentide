// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_start_two.test.ts - two sessions on one stand-in agent, in several forms of the stand-in and of the
// client. It prints one line per form with what arrived and when; it asserts nothing about the outcome.

import { test } from "bun:test";
import { START_ENV, STARTED } from "../harness/omp/loaded_marks.ts";
import { ACPClient } from "./acp.ts";
import { SessionStart } from "./session_start.ts";

interface Form { name: string; body: string; reader: "events" | "console"; tick?: boolean; own?: boolean; after?: number }

const BODY = {
  plain: "if (isOpen) say(id, sessions === 1 ? PARTS : []); answer();",
  answerFirst: "answer(); if (isOpen) say(id, sessions === 1 ? PARTS : []);",
  lineAfter: 'if (isOpen) say(id, sessions === 1 ? PARTS : []); answer(); setTimeout(() => process.stderr.write("after " + id + "\\n"), 0);',
};
const FORMS: Form[] = [
  { name: "events, report then answer", body: BODY.plain, reader: "events" },
  { name: "events, report then answer, the client's loop ticks", body: BODY.plain, reader: "events", tick: true },
  { name: "events, answer then report", body: BODY.answerFirst, reader: "events" },
  { name: "events, a stderr line after the answer", body: BODY.lineAfter, reader: "events" },
  { name: "console, report then answer", body: BODY.plain, reader: "console" },
  { name: "the client makes its own SessionStart", body: BODY.plain, reader: "events", own: true },
  { name: "right after a client that was ended without waiting", body: BODY.plain, reader: "events", own: true, after: 0 },
  { name: "3 s after a client that was ended without waiting", body: BODY.plain, reader: "events", own: true, after: 3000 },
  { name: "right after two clients that were ended without waiting", body: BODY.plain, reader: "events", own: true, after: -2 },
];

/** Every piece of stdout and stderr the client gets, with its time. */
function tap(c: ACPClient, log: string[], at: () => number): void {
  const x = c as unknown as { onData(s: string): void; takeStderr(s: string): void; env: Record<string, string> };
  const onData = x.onData.bind(c);
  const takeStderr = x.takeStderr.bind(c);
  const plain = (s: string): string => JSON.stringify(s.replaceAll(x.env[START_ENV] ?? "\0", "<value>"));
  x.onData = (s) => { log.push(`${at()}ms out ${plain(s)}`); onData(s); };
  x.takeStderr = (s) => { log.push(`${at()}ms err ${plain(s)}`); takeStderr(s); };
}

/** A client whose one session is refused: ACPClient ends it and does not wait for the end. */
async function endedClient(): Promise<void> {
  const c = new ACPClient(process.execPath, ["-e", script({ name: "", body: "if (isOpen) say(id, []); answer();", reader: "events" }), "--trusted-extension", "/r/security_extension.ts"], process.cwd());
  c.start();
  await c.request("session/new", {}, { timeoutMs: 10_000 }).catch(() => {});
}

const script = (f: Form): string => {
  const handle = `
    const m = JSON.parse(l);
    const id = m.params?.sessionId ?? "s" + ++sessions;
    const isOpen = /new|load/.test(m.method);
    const answer = () => console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { sessionId: id, saw: m.method } }));
    ${f.body}`;
  const head = `
    const start = process.env.${START_ENV};
    const say = (session, parts) => process.stderr.write("\\n${STARTED}" + JSON.stringify({ start, session, parts }) + "\\n");
    const PARTS = ["security_extension"];
    let sessions = 0, rest = "";`;
  return f.reader === "console"
    ? `${head}\n    for await (const l of console) {${handle}\n    }`
    : `${head}\n    process.stdin.on("data", (d) => { const lines = (rest + d).split("\\n"); rest = lines.pop(); for (const l of lines) { if (!l.trim()) continue;${handle}\n    } });`;
};

test("two sessions on one agent: what arrives, and when", async () => {
  for (const f of FORMS) {
    const args = ["-e", script(f), "--trusted-extension", "/r/security_extension.ts"];
    const starts = SessionStart.of(args)!;
    if (f.after !== undefined) {
      await endedClient();
      if (f.after === -2) await endedClient();
      if (f.after > 0) await Bun.sleep(f.after); // a real clock: the question is what the end of another process does to this one
    }
    const t0 = performance.now();
    const at = (): number => Math.round(performance.now() - t0);
    const pieces: string[] = [];
    const read = starts.read.bind(starts);
    starts.read = (chunk) => { pieces.push(`${at()}ms ${JSON.stringify(chunk.replaceAll(starts.env[START_ENV]!, "<value>"))}`); return read(chunk); };
    const c = f.own ? new ACPClient(process.execPath, args, process.cwd()) : new ACPClient(process.execPath, args, process.cwd(), {}, { starts });
    if (f.own) tap(c, pieces, at);
    c.start();
    const tick = f.tick ? setInterval(() => {}, 100) : undefined; // a real clock: the question is whether a turn of the loop changes what arrives
    const ask = (): Promise<string> => c.request<{ sessionId: string }>("session/new", f.own ? { sessionId: undefined, prompt: [] } : {}, { timeoutMs: 10_000 }).then((r) => `opened ${r.sessionId}`, (e: Error) => e.message.slice(0, 70));
    const first = await ask();
    const firstAt = at();
    const second = await ask();
    const secondAt = at();
    clearInterval(tick);
    await c.stop();
    console.log(`TWO-SESSIONS ${JSON.stringify({ form: f.name, platform: process.platform, needed: starts.needed, first, firstAt, second, secondAt, pieces })}`);
  }
}, 300_000);
