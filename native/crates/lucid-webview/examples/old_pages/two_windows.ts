// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: two windows on one session. The Rust app is played by this script, over the same engine routes the
// Rust app uses; the old window is the real one, in the Rust trial window. The agent is the scripted fake one.
//
//   bun two_windows.ts --bin <lucid-old-pages> [--port 7829]

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { BUILTIN_SKILLS } from "../../../../../desktop/shopping_skills.ts";
import { rustApp, within } from "./apps.ts";
import { startEngine } from "./engine.ts";

const arg = (name: string, or: string): string => { const i = process.argv.indexOf(`--${name}`); return i < 0 ? or : process.argv[i + 1]!; };
const root = mkdtempSync(join(tmpdir(), "old-pages-"));
const scripts = join(root, "workspace", "scripts"); // the agent sees its workspace only
mkdirSync(scripts, { recursive: true });
writeFileSync(join(scripts, "turn.json"), JSON.stringify({
  id: "turn", title: "turn", prompt: "go", keywords: ["go"], default: true,
  steps: [{ type: "say", text: "Before the question. " }, { type: "ask", command: "sudo true", output: "ran", deny: [{ type: "say", text: "It was denied. " }], ms: 200 }, { type: "pause", ms: 1500 }, { type: "say", text: "After the question." }],
}));

// A turn without a question: over long before the old window asks the next time whether one runs.
writeFileSync(join(scripts, "short.json"), JSON.stringify({ id: "short", title: "short", prompt: "quick", keywords: ["quick"], steps: [{ type: "say", text: "Done at once." }] }));

let failures = 0;
const check = (what: string, ok: boolean, more: unknown = ""): void => { if (!ok) failures++; console.log(`${ok ? "ok  " : "FAIL"} ${what}`, more); };
const until = async <T>(f: () => Promise<T>, ms = 15_000): Promise<T | null> => { for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(100)) { const v = await f().catch(() => null); if (v) return v; } return null; };

const engine = await startEngine(root, Number(arg("port", "7829")), { FAKE_ACP_MODE: "script", FAKE_ACP_SCRIPT_DIR: scripts });
const headers = { "x-lucid-token": engine.token, "content-type": "application/json" };
const get = async (p: string): Promise<any> => (await fetch(engine.url + p, { headers })).json();
const post = async (p: string, body: unknown): Promise<any> => (await fetch(engine.url + p, { method: "POST", headers, body: JSON.stringify(body) })).json();

type Ev = { type: string; id?: string; text?: string; snapshot?: { prompt: string }; options?: { optionId: string; kind?: string }[] };
/** The Rust window's side of a turn: its event stream. */
function stream(path: string, body: object): { events: Ev[]; ended: Promise<void>; next: (type: string) => Promise<Ev | null> } {
  const events: Ev[] = [];
  const ended = (async () => {
    const res = await fetch(engine.url + path, { method: "POST", headers, body: JSON.stringify(body) });
    let rest = "";
    for await (const chunk of res.body!.pipeThrough(new TextDecoderStream())) {
      const lines = (rest + chunk).split("\n");
      rest = lines.pop()!;
      for (const l of lines) if (l.trim()) events.push(JSON.parse(l) as Ev);
    }
  })();
  return { events, ended, next: (type) => until(async () => events.find((e) => e.type === type) ?? null) };
}
const allow = (e: Ev): string => (e.options!.find((o) => /once/.test(o.optionId)) ?? e.options![0]!).optionId;

const app = await rustApp(arg("bin", ""), engine, root);
/** What the page waited for: a browser keeps six connections to one address, so a few slow answers hold up the rest. */
const SLOW = `performance.getEntriesByType("resource").filter((r) => r.duration > 1000).map((r) => [new URL(r.name).pathname, Math.round(r.startTime), Math.round(r.requestStart), Math.round(r.responseEnd)])`;
const CARDS = `[...document.querySelectorAll(".perm")].filter((c) => c.offsetWidth && c.querySelector("[data-oid]:not([disabled])")).length`;
const THREAD = `document.getElementById("thread")?.innerText ?? ""`;
const openAt = async (place: string): Promise<void> => {
  const loaded = until(async () => app.events.filter((e) => e.ev === "load").length > seen);
  const seen = app.events.filter((e) => e.ev === "load").length;
  app.send({ cmd: "open", place });
  await loaded;
  await until(() => app.eval<boolean>(`!!document.getElementById("input")`));
};
try {
  await post("/api/uimode", { uiMode: "ask" });
  const settled = async (): Promise<string> => JSON.stringify([(await get("/api/chat/status")).data, (await get("/api/session/busy")).data, (await get("/api/settings")).data?.uiMode ?? null, (await get("/api/workspace")).data?.current ?? null]);

  // 1. Opening and closing changes nothing for the window that stays.
  const skill = `builtin:${BUILTIN_SKILLS[0]}`;
  await post("/api/skills", { overrides: { [skill]: false } });
  await get("/api/config"); // the Rust window has asked for it long ago, and that starts the session
  await until(async () => (await get("/api/session/busy")).data?.sessionId);
  const before = await settled();
  await openAt("reports");
  check("the old window opens at its place", !!(await until(() => app.eval<boolean>(`(document.querySelector(".reports-modal")?.offsetWidth ?? 0) > 0`))));
  await Bun.sleep(5000);
  const calls = (await app.eval<{ page: string[] }>("__op.routes()")).page;
  console.log("     calls that change something, by itself:", calls.filter((c) => !c.startsWith("GET ")).join(", ") || "none");
  console.log("     reads:", calls.filter((c) => c.startsWith("GET ")).map((c) => c.slice(4)).join(" "));
  check("session, mode and folder are as before", (await settled()) === before, { before, after: await settled() });

  check("a skill switched off stays off", (await get("/api/skills/overrides")).data?.[skill] === false);

  // 2. A turn the Rust window starts shows in the open old window; the question can be answered there.
  const one = stream("/api/chat", { text: "go one", requestId: crypto.randomUUID() });
  const ask = await one.next("permission");
  check("the Rust window gets the question", !!ask, ask?.options?.map((o) => o.optionId) ?? one.events);
  check("the old window shows the Rust window's turn and its question", !!(await until(() => app.eval<boolean>(`${CARDS} === 1 && (${THREAD}).includes("go one")`))), await app.eval(THREAD));
  await app.eval(`(document.querySelector('.perm [data-oid="${allow(ask!)}"]').click(), 1)`);
  const told = await one.next("permission-resolved");
  check("answered in the old window, the Rust window is told", told?.id === ask!.id);
  check("a second answer has no effect", (await post("/api/chat/permission", { id: ask!.id, optionId: null })).data?.resolved === false);
  await within(one.ended, 20_000, "turn one");
  check("the turn went on as answered", !(one.events.map((e) => e.text ?? "").join("")).includes("denied"));

  // 3. The other way round: the Rust window answers, the old window's card goes.
  await Bun.sleep(1000);
  const two = stream("/api/chat", { text: "go two", requestId: crypto.randomUUID() });
  const ask2 = await two.next("permission");
  check("the old window shows the second question", !!(await until(() => app.eval<boolean>(`${CARDS} === 1`))), ask2 ? "" : two.events);
  await post("/api/chat/permission", { id: ask2!.id, optionId: allow(ask2!) });
  check("answered in the Rust window, the old window takes its card away", !!(await until(() => app.eval<boolean>(`${CARDS} === 0`), 3000)));
  await within(two.ended, 20_000, "turn two");

  // 3b. A turn of the Rust window that is over before the old window asks again shows there too, once.
  const quick = stream("/api/chat", { text: "quick five", requestId: crypto.randomUUID() });
  const began = Date.now();
  await within(quick.ended, 20_000, "the short turn");
  const took = Date.now() - began;
  check("a turn that was over before the old window asked shows there", !!(await until(() => app.eval<boolean>(`(${THREAD}).includes("quick five") && (${THREAD}).includes("Done at once.")`), 8000)), { took, thread: await app.eval(THREAD) });
  await Bun.sleep(4500); // two more questions
  check("and it shows once", (await app.eval<number>(`(${THREAD}).split("quick five").length - 1`)) === 1 && (await app.eval<number>(`(${THREAD}).split("go two").length - 1`)) === 1, await app.eval(THREAD));

  // 4. The old window sends; the Rust window can follow.
  await until(() => app.eval<boolean>(`!document.getElementById("send")?.disabled || true`));
  await Bun.sleep(3000);
  await app.eval(`(() => { document.querySelector(".reports-modal")?.closest(".goal-scrim")?.remove(); const i = document.getElementById("input"); i.value = "go three"; i.dispatchEvent(new Event("input", { bubbles: true })); i.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true })); return 1; })()`);
  const status = await until(async () => (await get("/api/chat/status")).data?.running && (await get("/api/chat/status")).data);
  check("a turn sent from the old window runs", !!status);
  const three = stream("/api/chat/attach", { turnId: (status as { turnId: string }).turnId });
  const ask3 = await three.next("permission");
  check("the Rust window follows it, with its text and its question", three.events[0]?.snapshot?.prompt.includes("go three") === true && !!ask3);

  // 5. The window closes in the middle of a turn and with a draft.
  await app.eval(`(() => { const i = document.getElementById("input"); i.value = "not sent yet"; i.dispatchEvent(new Event("input", { bubbles: true })); return 1; })()`);
  await app.close("reports");
  check("closing hands over the draft", app.events.findLast((e) => e.ev === "closed")?.draft_chars === "not sent yet".length);
  check("closing does not stop the turn", (await get("/api/chat/status")).data?.running === true);

  // 6. Opened again in the middle of that turn, it shows the turn and the open question.
  await openAt("reports");
  check("opened again, it shows the running turn and the question", !!(await until(() => app.eval<boolean>(`${CARDS} === 1 && (${THREAD}).includes("go three")`))));
  await post("/api/chat/permission", { id: ask3!.id, optionId: null });
  await within(three.ended, 20_000, "turn three");
  check("denied means denied", three.events.map((e) => e.text ?? "").join("").includes("denied"));

  // 7. Both send at once: one turn runs, the second text is a note to it, not a second turn.
  const four = stream("/api/chat", { text: "go four", requestId: crypto.randomUUID() });
  await four.next("permission");
  const id = (await get("/api/chat/status")).data.turnId;
  const five = stream("/api/chat", { text: "and this too", requestId: crypto.randomUUID() });
  await five.next("turn-snapshot");
  check("a second text while a turn runs joins that turn", (await get("/api/chat/status")).data.turnId === id);
  await post("/api/chat/permission", { id: (await four.next("permission"))!.id, optionId: null });
  await within(four.ended, 20_000, "turn four");

  const slow = await app.eval<unknown>(SLOW);
  console.log("     requests over a second [path, asked, sent, answered]:", JSON.stringify(slow));

  // 8. A frame and what it is allowed.
  await app.close("reports");
  await openAt("preview");
  const guide = (await get("/api/guides")).data.choosing as string;
  await until(() => app.eval<boolean>(`document.getElementById("preview")?.hidden === false`));
  await app.eval(`(document.getElementById("prevPath").value = ${JSON.stringify(guide)}, document.getElementById("prevOpen").click(), 1)`);
  check("a guide opens in its frame", !!(await until(() => app.eval<number>(`__op.ready("guide")`))));
  const addresses = await app.eval<string>(`JSON.stringify([...document.querySelectorAll("iframe")].map((f) => f.src).concat(performance.getEntriesByType("resource").map((r) => r.name)))`);
  check("its address carries a ticket, and no address or log the token", /preview\/serve\?[^"]*&k=[0-9a-f]{32}/.test(addresses) && !addresses.includes(engine.token) && !JSON.stringify(app.events).includes(engine.token) && !readFileSync(join(root, "engine.log"), "utf8").includes(engine.token));
  const src = /"([^"]*preview\/serve\?[^"]*)"/.exec(addresses)![1]!;
  const other = src.replace(/path=[^&]*/, `path=${encodeURIComponent(guide.replace("choosing_a_provider", "gemini_plans"))}`);
  check("the ticket opens nothing else", (await fetch(src)).status === 200 && (await fetch(other)).status === 403 && (await fetch(src.replace(/&k=.*/, ""))).status === 403);
} catch (e) { failures++; console.error(String(e)); }
finally { await app.stop(); await engine.stop(); rmSync(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); }
console.log(failures ? `${failures} failed` : "all checks passed");
process.exit(failures ? 1 : 0);
