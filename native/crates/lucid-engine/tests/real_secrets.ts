// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The secret an agent asks for, with the chat in the Rust engine, the real omp and its own `request_secret` tool: the
// dialog is an event of the turn, the value goes from the window's routes into the vault, and nowhere else.
//
//   bun native/crates/lucid-engine/tests/real_secrets.ts <lucid-engine-rs>

import { chmodSync, existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { asKeyring, check, lucid, until, WINDOWS } from "./real_common.ts";
import { heard, model, order, say, useModel, no, type Call, type Turn } from "./real_model.ts";

const L = await lucid("real omp");
useModel(L.home);
const opened = join(L.root, "opened");
if (!WINDOWS) {
  asKeyring(L.root);
  writeFileSync(join(L.root, "bin", "xdg-open"), `#!/bin/sh\nprintf %s "$1" > "${opened}"\n`);
  chmodSync(join(L.root, "bin", "xdg-open"), 0o755);
}

/** No other text of a run looks like these. */
const VALUES = ["sk-live0test0ONE0aaaaaaaaaaaaaaaaaaaa", "sk-live0test0TWO0bbbbbbbbbbbbbbbbbbbb", "pw-live0test0FILE0cccccccccccc", "pw-live0test0TEXT0dddddddddddd", "pw-live0test0LATE0eeeeeeeeeeee"] as const;
const [FIRST, SECOND, FROM_FILE, FROM_TEXT, LATE] = VALUES;

const wish = (more: object = {}): Call => ({ name: "request_secret", args: { name: "Test key", purpose: "To call the test service.", kind: "apikey", envName: "OPENAI_API_KEY", ...more } });
interface View { id: string; ref: string; name: string; requester: string; workspace: string | null; replaces: boolean }
type Json = Record<string, unknown>;
const call = async (path: string, body?: unknown, headers?: Record<string, string>): Promise<{ status: number; body: Json }> => {
  const r = await L.ask(body === undefined ? "GET" : "POST", path, body, headers);
  const text = await r.text(); // a refused token is answered in words
  return { status: r.status, body: text.startsWith("{") ? JSON.parse(text) as Json : {} };
};
const pending = async (): Promise<View[]> => ((await call("/api/secret/pending")).body.data as { requests: View[] }).requests;
const waits = (n = 1): Promise<View[]> => until(`${n} requests`, async () => { const p = await pending(); return p.length === n ? p : null; });
const none = (): Promise<true> => until("no request", async () => (await pending()).length === 0 || null);
const toolResult = (): string => heard.findLast((m) => m.includes('"stored"')) ?? "";
const turn = (calls: Call[]): Promise<Turn> => say(L.ask, order(calls), no);
const shows = (t: Turn): Json[] => t.events.filter((e) => e.type === "secret-request") as unknown as Json[];

/** The processes whose environment has `name`, with its value. */
const withVariable = (name: string): { pid: string; value: string }[] => readdirSync("/proc").filter((p) => /^\d+$/.test(p)).flatMap((pid) => {
  try {
    const set = readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").find((v) => v.startsWith(`${name}=`));
    return set ? [{ pid, value: set.slice(name.length + 1) }] : [];
  } catch { return []; }
});
/** Where `text` is among the command lines and environments of the processes of this user. */
const inProcesses = (text: string, file: "cmdline" | "environ"): string[] => readdirSync("/proc").filter((p) => /^\d+$/.test(p) && p !== String(process.pid)).filter((pid) => {
  try { return readFileSync(`/proc/${pid}/${file}`, "utf8").includes(text); } catch { return false; }
});
/** The files under `dir` that hold `text`. */
const inFiles = (dir: string, text: string): string[] => readdirSync(dir, { recursive: true, withFileTypes: true }).flatMap((e) => {
  const path = join(e.parentPath, e.name);
  try { return e.isFile() && statSync(path).size < 32 << 20 && readFileSync(path).includes(text) ? [path] : []; } catch { return []; }
});

await L.run(async () => {
  let door = await L.start();
  const events: Turn[] = [];

  console.log("the dialog and the value");
  const first = turn([wish()]);
  const [view] = await waits();
  check("the card says who asks and where the value goes", view!.requester === "Main agent" && view!.ref === "key:OPENAI_API_KEY" && view!.workspace === null && !view!.replaces, view);
  if (!WINDOWS) {
    const [agent] = withVariable("LUCID_SECRET_REQUEST_TOKEN");
    check("the agent's start got a token of its own", agent && agent.value.length >= 32);
    const token = { "x-lucid-token": agent!.value };
    check("that token is on no command line", inProcesses(agent!.value, "cmdline").length === 0);
    check("the window's token does not open a request", (await call("/api/secret/request", { name: "a", purpose: "b" })).status === 403);
    check("the agent's token reads no request", (await call("/api/secret/pending", undefined, token)).status === 403);
    check("the agent's token submits nothing", (await call("/api/secret/submit", { id: view!.id, value: SECOND }, token)).status === 403);
    check("only a POST asks", (await call("/api/secret/request", undefined, token)).status === 405);
    // Two more fill the room; the fourth is told so at once.
    const more = ["Second key", "Third key"].map((name) => call("/api/secret/request", { name, purpose: "To test." }, token));
    const three = await waits(3);
    const full = (await call("/api/secret/request", { name: "Fourth", purpose: "To test." }, token)).body.data as Json;
    check("a fourth request is refused", full.stored === false && String(full.reason).startsWith("busy"), full);
    const leak = (await call("/api/secret/request", { name: "x", purpose: `use ${SECOND}` }, token)).body.data as Json;
    check("a value in the request is refused", leak.stored === false && !JSON.stringify(leak).includes(SECOND), leak);
    for (const other of three.slice(1)) check("a request is canceled", ((await call("/api/secret/cancel", { id: other.id })).body.data as Json).cancelled === true);
    for (const r of await Promise.all(more)) check("and its caller is told", JSON.stringify(r.body.data) === '{"stored":false,"reason":"cancelled"}', r.body);
  }
  const taken = await call("/api/secret/submit", { id: view!.id, value: ` ${FIRST}\n` });
  check("the window gets the metadata", JSON.stringify(taken.body.data) === JSON.stringify({ stored: true, ref: "key:OPENAI_API_KEY", kind: "apikey", label: "Test key", envName: "OPENAI_API_KEY", last4: "aaaa" }), taken.body);
  check("a request has one answer", (await call("/api/secret/submit", { id: view!.id, value: SECOND })).status === 404);
  check("nothing is left to cancel", ((await call("/api/secret/cancel", { id: view!.id })).body.data as Json).cancelled === false);
  events.push(await first);
  const cards = shows(events[0]!).map((e) => e.request as View);
  check("the dialog was an event of the turn", cards.filter((c) => c.id === view!.id).length === 1, cards);
  check("no approval card stood before it", events[0]!.cards.length === 0, events[0]!.cards);
  check("the model hears that it is stored, and where", toolResult().includes('{"stored":true,"ref":"key:OPENAI_API_KEY","envName":"OPENAI_API_KEY"}'), toolResult());

  console.log("replacing, canceling, a picked file");
  const again = turn([wish()]);
  const [second] = await waits();
  check("the card says that it replaces", second!.replaces && String((second as unknown as Json).replacesLabel).includes("aaaa"), second);
  const unasked = await call("/api/secret/submit", { id: second!.id, value: SECOND });
  check("without a yes nothing is replaced", unasked.status === 409 && unasked.body.code === "confirm-replace" && (await pending()).length === 1, unasked.body);
  check("an empty value is not taken", (await call("/api/secret/submit", { id: second!.id, value: " \n", confirmReplace: true })).body.code === "empty");
  await call("/api/secret/cancel", { id: second!.id });
  events.push(await again);
  check("the model hears of the cancel", toolResult().includes('{"stored":false,"reason":"cancelled"}'), toolResult());

  const picked = join(L.root, "picked");
  writeFileSync(picked, `${FROM_FILE}\n`, { mode: 0o600 });
  const third = turn([wish({ envName: "TEST_DB_PASSWORD", kind: "password", name: "Database" })]);
  const [db] = await waits();
  check("another name is kept to the workspace", db!.ref.startsWith("ws:") && db!.workspace === "ws", db);
  check("a relative path is no file", (await call("/api/secret/submit-file", { id: db!.id, path: "picked" })).body.code === "file");
  const fromFile = await call("/api/secret/submit-file", { id: db!.id, path: picked });
  check("the engine reads the picked file", fromFile.status === 200 && (fromFile.body.data as Json).last4 === "cccc", fromFile.body);
  events.push(await third);
  writeFileSync(picked, "");

  if (!WINDOWS) {
    console.log("the text file");
    const fourth = turn([wish({ envName: "TEST_API_PASSWORD", kind: "password", name: "Service" })]);
    const [text] = await waits();
    const started = (await call("/api/secret/fallback", { id: text!.id })).body.data as { path: string };
    await until("the editor", async () => existsSync(opened) && readFileSync(opened, "utf8") === started.path);
    check("the editor got a file that only its user reads", (statSync(started.path).mode & 0o777) === 0o600 && (statSync(dirname(started.path)).mode & 0o777) === 0o700);
    check("it is not in the workspace", !started.path.startsWith(L.ws), started.path);
    const answer = call("/api/secret/fallback/wait", { id: text!.id });
    writeFileSync(started.path, `${FROM_TEXT}\n`);
    const saved = await answer;
    check("the save is taken", saved.status === 200 && (saved.body.data as Json).last4 === "dddd", saved.body);
    check("file and folder are gone", !existsSync(started.path) && !existsSync(dirname(started.path)));
    events.push(await fourth);

    console.log("a turn that is stopped");
    const fifth = turn([wish({ envName: "TEST_LATE_PASSWORD", kind: "password" })]);
    const [late] = await waits();
    const file = (await call("/api/secret/fallback", { id: late!.id })).body.data as { path: string };
    await call("/api/chat/cancel", {});
    await none();
    events.push(await fifth);
    check("a value after that is not taken", (await call("/api/secret/submit", { id: late!.id, value: LATE })).status === 404);
    await until("the file to be removed", async () => !existsSync(dirname(file.path)));
    check("the file of a stopped turn is gone", true);

    console.log("an engine that crashes with a file open");
    const sixth = turn([wish({ envName: "TEST_LATE_PASSWORD", kind: "password" })]).catch(() => null);
    const [last] = await waits();
    const kept = (await call("/api/secret/fallback", { id: last!.id })).body.data as { path: string };
    await L.crash(door);
    await sixth;
    door = await L.start();
    await call("/api/chat/status");
    await until("the folder to be swept", async () => !existsSync(dirname(kept.path)));
    check("the next start removed the folder of the dead engine", true);

    console.log("the app is closed with a dialog open");
    const seventh = turn([wish({ envName: "TEST_LATE_PASSWORD", kind: "password" })]).catch(() => null);
    const [open] = await waits();
    const left = (await call("/api/secret/fallback", { id: open!.id })).body.data as { path: string };
    await L.stop(door);
    await seventh;
    check("closing ends the request and removes its folder", !existsSync(dirname(left.path)));
    door = await L.start();
    check("nothing waits after the next start", (await pending()).length === 0);
  }

  console.log("where the values are");
  const log = L.log();
  const streams = JSON.stringify(events);
  for (const value of VALUES) {
    check(`…${value.slice(-4)} is in no log and no stream`, !log.includes(value) && !streams.includes(value) && !heard.join("\n").includes(value));
    check(`…${value.slice(-4)} is in no file of the home, the data or the workspace`, inFiles(L.root, value).length === 0, inFiles(L.root, value));
    if (!WINDOWS) {
      check(`…${value.slice(-4)} is on no command line`, inProcesses(value, "cmdline").length === 0, inProcesses(value, "cmdline"));
      // A stored key is handed to omp, which it is for; a value that was refused is handed to nothing.
      const holders = inProcesses(value, "environ").map((pid) => readFileSync(`/proc/${pid}/cmdline`, "utf8").replaceAll("\0", " "));
      const others = value === SECOND || value === LATE ? holders : holders.filter((c) => !c.includes("pi-coding-agent"));
      check(`…${value.slice(-4)} is in no environment it is not for`, others.length === 0, others);
    }
  }
  const audit = await until("the audit", async () => {
    const said = readFileSync(join(L.home, ".omp", "lucid-audit.jsonl"), "utf8").split("\n").filter((l) => l.includes('"secret_intake"'));
    return ["prompt", "allow", "block"].every((d) => said.some((l) => l.includes(`"decision":"${d}"`))) ? said : null;
  });
  check("the audit has what was asked and what became of it", audit.some((l) => l.includes('stored \\"Test key\\" as key:OPENAI_API_KEY via dialog')), audit.slice(0, 3));
  await L.stop(door);
});
await model.stop(true);
