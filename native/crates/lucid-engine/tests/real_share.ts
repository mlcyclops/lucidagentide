// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Sharing a session before the REAL engine (desktop/dev.ts), over the relay that engine serves on this machine, in
// both directions: the TypeScript engine hosts and this program is the guest, then this program hosts and guests are
// the TypeScript ones and its own. Run with: bun real_share.ts <lucid-engine-rs>

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { importRoomKey } from "../../../../desktop/collab/crypto.ts";
import type { LucidCollabFrame } from "../../../../desktop/collab/frames.ts";
import { CollabGuest } from "../../../../desktop/collab/guest.ts";
import { parseShareLink } from "../../../../desktop/collab/link.ts";
import { startRelayServer } from "../../../../desktop/collab/relay_server.ts";
import { CollabSocket } from "../../../../desktop/collab/relay_client.ts";
import { asPackage, check, freePort, lucid, until } from "./real_common.ts";

interface Line { kind?: string; type?: string; reason?: string; readOnly?: boolean; [k: string]: unknown }
interface Share { fullLink: string; viewLink: string }

const L = await lucid((root) => {
  const steps = join(root, "home", "steps.json");
  writeFileSync(steps, JSON.stringify({ chat: true, models: { offered: ["p/one"] }, prompts: { hello: [{ chunk: "good day" }], later: [{ chunk: "good night" }] } }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "home", "trace") })});`;
});
asPackage(L.root);

interface Answer { ok: boolean; error?: string; data?: unknown }
const post = (path: string, body: object = {}): Promise<Answer> =>
  L.ask("POST", path, body).then((r) => r.json() as Promise<Answer>); // each check reads it

/** Joins through this program and keeps reading what the window would be told. */
async function watch(link: string): Promise<{ lines: Line[]; over: Promise<void> }> {
  const r = await L.ask("POST", "/api/collab/join", { link });
  check("the join is answered by this program, as NDJSON", !r.headers.has("date") && r.headers.get("content-type")?.startsWith("application/x-ndjson"), [...r.headers]);
  const lines: Line[] = [];
  const over = (async () => {
    let held = "";
    const text = new TextDecoder();
    for await (const piece of r.body ?? []) {
      held += text.decode(piece, { stream: true });
      const whole = held.split("\n");
      held = whole.pop() ?? "";
      for (const line of whole.filter(Boolean)) lines.push(JSON.parse(line));
    }
  })();
  return { lines, over };
}

const inbox = async (what: "prompt" | "abort" | "model"): Promise<unknown> =>
  await until(`the ${what} of the guest`, async () => {
    const r = await L.reply<Record<string, unknown>>("/api/collab/guest-inbox");
    return r.data[what];
  });

/** A TypeScript guest, as an app released before is one. */
async function released(name: string, link: string): Promise<{ guest: CollabGuest; heard: { type: string; text?: string }[]; ended: string[] }> {
  const to = parseShareLink(link);
  const socket = new CollabSocket({ wsUrl: `${to.relay}/r/${to.roomId}`, role: "guest", key: await importRoomKey(to.key) });
  const heard: { type: string; text?: string }[] = [];
  const ended: string[] = [];
  const guest = new CollabGuest(socket, { name, writeToken: to.writeToken }, { onEvent: (e) => heard.push(e), onEnd: (why) => ended.push(why) });
  guest.start();
  await until(`${name} to be in`, async () => /live|ended/.test(guest.view().phase));
  // The answer with the link does not wait for the host to be in the room.
  if (guest.view().note === "no such room") { await Bun.sleep(100); return released(name, link); }
  await until(`${name} to be in`, async () => guest.view().phase === "live");
  return { guest, heard, ended };
}

/** A guest that sends what no app of ours sends with this link. */
async function forger(link: string, frames: LucidCollabFrame[]): Promise<LucidCollabFrame[]> {
  const to = parseShareLink(link);
  const socket = new CollabSocket({ wsUrl: `${to.relay}/r/${to.roomId}`, role: "guest", key: await importRoomKey(to.key) });
  const got: LucidCollabFrame[] = [];
  socket.onFrame = (frame) => got.push(frame);
  socket.onOpen = () => { for (const frame of frames) socket.send(frame, 0); };
  socket.connect();
  await until("the host to answer the forger", async () => got.filter((f) => f.t === "error").length >= frames.length - 1);
  socket.close();
  return got;
}

/** Why a TypeScript guest ended. It opens the host's goodbye later than it sees the relay close the room, so either. */
const over = (g: { ended: string[] }): boolean => g.ended[0] === "host ended the session" || g.ended[0] === "room closed";

const audited = (): { event: string; transport?: string; access?: string; guest?: string; roomId?: string }[] =>
  readFileSync(join(L.home, ".omp", "lucid-events.ndjson"), "utf8").split("\n").filter((l) => l.includes("collab_"))
    .map((l) => { const e = JSON.parse(l); return { ...e, ...e.payload, event: e.event_name ?? e.event ?? e.name }; });

await L.run(async () => {
  console.log("the TypeScript engine hosts");
  const door = await L.start({ "share-host": "typescript" });
  // A turn first: the models a guest may pick are the ones the agent offered.
  await L.ask("POST", "/api/chat", { text: "hello" }).then((r) => r.text());
  const port = await freePort();
  await L.reply("/api/collab/relay/serve", "POST", { port });
  const share = (await L.reply<Share>("/api/collab/start", "POST", { allowEdit: true, favModels: ["p/one"] })).data;
  const at = (link: string): string => (parseShareLink(link).relay ? link : `ws://127.0.0.1:${port}/${link}`);

  console.log("who may not join");
  const bare = await fetch(`http://127.0.0.1:${L.port}/api/collab/join`, { method: "POST", body: JSON.stringify({ link: at(share.fullLink) }) });
  check("a caller without the window's token is refused", bare.status === 401 || bare.status === 403, bare.status);
  check("a link that is none", (await post("/api/collab/join", { link: "nonsense" })).error === "that invite link is malformed");
  check("nothing is joined", (await post("/api/collab/guest-prompt", { text: "x" })).error === "you are not connected to a shared session");

  console.log("a guest with the view link");
  const viewer = await watch(at(share.viewLink));
  const welcomed = await until("the welcome", async () => viewer.lines.find((l) => l.kind === "welcome"));
  check("it is read-only", welcomed.readOnly === true, welcomed);
  for (const [path, body] of [["guest-prompt", { text: "x" }], ["guest-model", { value: "p/one" }], ["guest-workspace", { id: 0 }]] as const) {
    const answer = await post(`/api/collab/${path}`, body);
    check(`${path} is refused`, !answer.ok && /read-only|edit link/.test(answer.error ?? ""), answer);
  }

  console.log("a guest with the full link");
  const editor = await watch(at(share.fullLink));
  await viewer.over;
  check("joining again leaves the share before", viewer.lines.at(-1)?.kind === "end", viewer.lines.at(-1));
  const second = await until("the welcome", async () => editor.lines.find((l) => l.kind === "welcome"));
  check("it may write", second.readOnly === false && Array.isArray(second.participants) && Array.isArray(second.transcript), second);
  await until("the host to take the guest in", async () => (await L.reply<{ participants: { role: string }[] }>("/api/collab/status")).data.participants.some((p) => p.role === "guest"));
  check("a prompt is sent", (await post("/api/collab/guest-prompt", { text: "hello from the other side" })).ok);
  const asked = await inbox("prompt") as { text: string; from: string };
  check("the host has it", asked.text === "hello from the other side" && asked.from.length > 0, asked);
  check("an abort is sent", (await post("/api/collab/guest-abort")).ok);
  check("the host has it too", await inbox("abort") === true);
  await until("the models to be offered", async () => (await post("/api/collab/guest-model", { value: "p/one" })).ok);
  check("a model is asked for", true);
  check("and the host has that", (await inbox("model") as { value: string }).value === "p/one");

  console.log("the end");
  check("leave", (await post("/api/collab/leave")).ok);
  await editor.over;
  check("the window is told", editor.lines.at(-1)?.kind === "end" && editor.lines.at(-1)?.reason === "you left the session", editor.lines.at(-1));
  await until("the host to see the guest gone", async () => (await L.reply<{ participants: { role: string }[] }>("/api/collab/status")).data.participants.every((p) => p.role !== "guest"));
  const last = await watch(at(share.fullLink));
  await until("the welcome", async () => last.lines.find((l) => l.kind === "welcome"));
  await L.reply("/api/collab/stop", "POST", {});
  await last.over;
  check("the host stopping ends the stream", last.lines.at(-1)?.kind === "end", last.lines.at(-1));

  console.log("this program hosts");
  await L.give(door, {});
  await until("the group to change hands", async () => (await L.reply("/api/collab/status")).by === "rust");
  const own = async <T>(path: string, method = "GET", body?: unknown): Promise<T> => {
    const reply = await L.reply<T>(path, method, body);
    check(`${method} ${path} is answered by this program`, reply.by === "rust");
    return reply.data;
  };
  for (const path of ["start", "stop", "token", "preview", "relay", "p2p", "audit", "authorize-connect", "authorize-host"]) {
    const r = await fetch(`http://127.0.0.1:${L.port}/api/collab/${path}`, { method: "POST", body: "{}" });
    check(`${path} without the window's token is refused`, r.status === 401 || r.status === 403, r.status);
  }
  for (const path of ["status", "guest-inbox"]) {
    const r = await fetch(`http://127.0.0.1:${L.port}/api/collab/${path}`);
    check(`${path} without the window's token is refused`, r.status === 401 || r.status === 403, r.status);
  }
  interface Status extends Share { active: boolean; allowEdit?: boolean; relaySource?: string; participantCount: number; participants: { name: string; role: string; access: string }[] }
  // The engine that started anew serves no relay yet.
  check("without a relay nothing starts", (await post("/api/collab/start", { allowEdit: true })).error === "could not start the share");
  await L.reply("/api/collab/relay/serve", "POST", { port });
  check("this device's own relay is the TypeScript engine's", (await own<Status>("/api/collab/start", "POST", {})).relaySource === "embedded");
  await L.reply("/api/collab/relay/serve", "POST", { enabled: false });
  const gone = await until("the share to end with its relay", async () => {
    const s = (await L.reply<Status & { shareEnded?: string }>("/api/collab/status")).data;
    return !s.active && s;
  });
  check("the window is told why", /relay/.test(gone.shareEnded ?? ""), gone);
  await L.reply("/api/collab/relay/serve", "POST", { port });
  // From here on a relay that no engine takes with it when it starts anew.
  const apart = startRelayServer({ port: await freePort(), hostname: "127.0.0.1" });
  await L.reply("/api/collab/relay/serve", "POST", { enabled: false });
  await own("/api/collab/relay", "POST", { url: `ws://127.0.0.1:${apart.port}` });

  console.log("both engines answer alike");
  // The settings change hands with it: the TypeScript engine as it is on its own.
  const owned = async (by: "rust" | "typescript"): Promise<void> => {
    await L.give(door, by === "rust" ? {} : { "share-host": "typescript", settings: "typescript" });
    await until("the group to change hands", async () => (await L.reply("/api/collab/status")).by === by);
  };
  const answers = async (): Promise<string[]> => {
    const said: string[] = [];
    const call = async (path: string, body?: unknown, method = body === undefined ? "GET" : "POST"): Promise<void> => {
      const r = await L.ask(method, `/api/collab/${path}`, body);
      // The room, its keys and the time are new each time.
      const text = (await r.text()).replace(/"(roomId|fullLink|viewLink|browserLink|browserViewLink)":"[^"]*"/g, '"$1":"*"').replace(/"startedAt":\d+/g, '"startedAt":0');
      said.push(`${method} ${path} ${JSON.stringify(body) ?? ""} -> ${r.status} ${text}`);
    };
    await call("status");
    await call("relay", { url: "ftp://relay.example" });
    await call("relay", { url: `  ws://127.0.0.1:${apart.port}/  `, publicOptIn: false });
    await call("relay");
    await call("p2p", { preferDirect: true, iceUrls: [" turn:a.example ", "stun:b.example", ""], turnUsername: " u ", turnCredential: " made-up " });
    await call("p2p", { iceUrls: ["turn:a.example", "turns:new.example"] });
    await call("p2p");
    await call("p2p", { preferDirect: false, iceUrls: [], turnUsername: "", turnCredential: "" });
    for (const endpoint of [undefined, "  ", "ws://127.0.0.1:1", "not an address", "ws://10.0.0.1/x", "wss://my.omp.sh"]) {
      await call("authorize-connect", { endpoint });
      await call("authorize-host", { wsBase: endpoint });
    }
    for (const token of [{ idToken: "made-up", expiresAt: 4_000_000_000_000 }, { idToken: "" }, { idToken: "made-up", expiresAt: 1 }, {}]) await call("token", token);
    await call("preview", { image: "data:image/png;base64,AA==" });
    await call("audit", { action: "nonsense" });
    await call("audit", {});
    await call("stop", {});
    await call("start", { allowEdit: "yes" });
    await call("status");
    await call("start", { allowEdit: true, favModels: [3, "p/one"] });
    await call("status");
    await call("preview", { image: "http://relay.example/a.png" });
    await call("preview", { image: "data:image/png;base64,AA==", label: "x".repeat(200) });
    await call("guest-inbox");
    await call("stop", {});
    await call("status");
    return said;
  };
  const here = await answers();
  await owned("typescript");
  const there = await answers();
  await owned("rust");
  const other = here.flatMap((line, i) => (line === there[i] ? [] : [{ rust: line, typescript: there[i] }]));
  check(`${here.length} requests are answered alike`, here.length === there.length && !other.length, other);
  const hosted = await own<Status>("/api/collab/start", "POST", { allowEdit: true, favModels: ["p/one"] });
  check("the share runs and may be driven", hosted.active && hosted.allowEdit === true, hosted);
  const viewer2 = await released("Ann", at(hosted.viewLink));
  const phone = await released("Phone", at(hosted.fullLink));
  check("the view link only watches", viewer2.guest.view().readOnly && !phone.guest.view().readOnly);
  const roster = await until("the roster", async () => {
    const s = (await L.reply<Status>("/api/collab/status")).data;
    return s.participantCount === 2 && s.participants;
  });
  check("the host knows who is here", roster.map((p) => `${p.name}:${p.access}`).sort().join() === "Ann:view,Phone:edit", roster);

  console.log("a forged write with the view link");
  const forged = await forger(at(hosted.viewLink), [
    { t: "hello", protocol: 1, name: "Eve", writeToken: "A".repeat(22) },
    { t: "prompt", text: "do it" },
    { t: "abort" },
    { t: "set-model", value: "p/one" },
    { t: "interject", target: "master", text: "and this" },
  ]);
  check("every write is refused", forged.filter((f) => f.t === "error").length >= 4, forged);
  const welcome = forged.find((f) => f.t === "welcome");
  check("the welcome is read-only and holds no path of this machine", welcome?.t === "welcome" && welcome.readOnly === true && !JSON.stringify(welcome).includes(L.root), welcome);
  const untouched = (await L.reply<Record<string, unknown>>("/api/collab/guest-inbox")).data;
  check("nothing of it reaches the window", !untouched.prompt && !untouched.abort && !untouched.model && !untouched.workspace, untouched);

  console.log("what guests see and do");
  await L.ask("POST", "/api/chat", { text: "hello" }).then((r) => r.text());
  await until("the guests to see the turn", async () => [viewer2, phone].every((g) => g.heard.some((e) => e.type === "done")));
  check("they see the answer", viewer2.heard.filter((e) => e.type === "token").map((e) => e.text).join("") === "good day", viewer2.heard);
  check("the phone writes", phone.guest.sendPrompt("hello from the phone"));
  const theirs = await inbox("prompt") as { text: string; from: string };
  check("the window is asked", theirs.text === "hello from the phone" && theirs.from === "Phone", theirs);
  await until("the phone to have the models", async () => phone.guest.setModel("p/one"));
  check("a model pick waits for the window", (await inbox("model") as { value: string }).value === "p/one");

  console.log("this program as its own guest");
  const both = await watch(at(hosted.fullLink));
  await until("the welcome", async () => both.lines.find((l) => l.kind === "welcome"));
  await until("the host to take it in", async () => (await L.reply<Status>("/api/collab/status")).data.participantCount === 3);
  check("it writes", (await post("/api/collab/guest-prompt", { text: "hello from myself" })).ok);
  check("the window is asked again", (await inbox("prompt") as { text: string }).text === "hello from myself");

  console.log("the host ends the share");
  phone.guest.sendPrompt("too late?");
  await own("/api/collab/stop", "POST", {});
  await both.over;
  await until("every guest to be out", async () => viewer2.ended.length && phone.ended.length);
  check("they are told why", both.lines.at(-1)?.reason === "host ended the session" && over(viewer2) && over(phone), [both.lines.at(-1), viewer2.ended, phone.ended]);
  check("nothing of the share is left for the window", !(await L.reply<Record<string, unknown>>("/api/collab/guest-inbox")).data.prompt);
  check("the share is over", !(await L.reply<Status>("/api/collab/status")).data.active);
  const late = await watch(at(hosted.fullLink));
  await late.over;
  check("the link is dead", !late.lines.some((l) => l.kind === "welcome") && late.lines.at(-1)?.kind === "end", late.lines);

  console.log("the audit");
  const mine = audited().filter((e) => e.roomId === parseShareLink(at(hosted.fullLink)).roomId);
  const count = (event: string): number => mine.filter((e) => e.event === event).length;
  check("start and stop are audited", count("collab_share_started") === 1 && count("collab_share_stopped") === 1, mine);
  check("each guest is audited", ["Ann", "Phone", "Eve"].every((n) => mine.some((e) => e.event === "collab_guest_joined" && e.guest === n)), mine);
  check("the audit has no key and no link", !JSON.stringify(mine).includes(hosted.fullLink.slice(-30)), mine);
  await own("/api/collab/audit", "POST", { action: "share_started", meta: { transport: "direct-p2p", access: "view", key: "secret-here" } });
  check("a made-up action is not audited", (await post("/api/collab/audit", { action: "anything" })).ok === false);
  check("only the known fields are kept", !readFileSync(join(L.home, ".omp", "lucid-events.ndjson"), "utf8").includes("secret-here"));

  console.log("a share started right after a stop");
  await own("/api/collab/start", "POST", {});
  await own("/api/collab/stop", "POST", {});
  const anew = await own<Status>("/api/collab/start", "POST", {});
  await L.ask("POST", "/api/chat", { text: "later" }).then((r) => r.text());
  const next = await released("Cy", at(anew.viewLink));
  await until("the guest to hold the turn of the first moment", async () => next.guest.view().transcript.some((t) => t.text.includes("good night")));
  check("its first events reached it", true);
  await own("/api/collab/stop", "POST", {});

  console.log("a link whose room is none");
  const odd = await post("/api/collab/join", { link: `ws://127.0.0.1:${apart.port}/r/a?b.${"A".repeat(43)}` });
  check("it is not dialed", odd.error === "that invite link is malformed", odd);

  console.log("the relay goes while this program is the guest");
  const third = startRelayServer({ port: await freePort(), hostname: "127.0.0.1" });
  await own("/api/collab/relay", "POST", { url: `ws://127.0.0.1:${third.port}` });
  const lost = await own<Status>("/api/collab/start", "POST", { allowEdit: true });
  const mine3 = await watch(lost.fullLink);
  await until("the welcome", async () => mine3.lines.find((l) => l.kind === "welcome"));
  third.stop();
  const redial = await until("the window to hear of the redial", async () => mine3.lines.find((l) => l.kind === "notice" && l.redialing === true));
  check("it says once that the link is lost, without a close code", /^Connection lost( \((?!connection lost|code )[^()]*\))?\. Trying again\.$/.test(String(redial.message)), redial);
  const unsent = await post("/api/collab/guest-prompt", { text: "into the void" });
  check("nothing is said to be sent", !unsent.ok && unsent.error === "you are not connected to a shared session", unsent);
  await post("/api/collab/leave");
  await mine3.over;
  await own("/api/collab/stop", "POST", {});

  console.log("a relay that sends without end");
  const flooding = Bun.serve({
    port: await freePort(),
    hostname: "127.0.0.1",
    fetch: (req, server) => (server.upgrade(req, { data: undefined }) ? undefined : new Response(null, { status: 404 })),
    websocket: {
      open(ws) {
        const more = (): void => {
          if (ws.readyState !== 1) return;
          for (let i = 0; i < 2_000; i++) ws.send('{"t":"pong"}');
          setTimeout(more, 20);
        };
        more();
      },
      message() {},
    },
  });
  await own("/api/collab/relay", "POST", { url: `ws://127.0.0.1:${flooding.port}` });
  await own("/api/collab/start", "POST", {});
  check("the status answers while it sends", (await own<Status>("/api/collab/status")).active);
  const flooded = await until("the share to end", async () => {
    const s = (await L.reply<Status & { shareEnded?: string }>("/api/collab/status")).data;
    return !s.active && s;
  });
  check("with the reason", /far more than a share needs/.test(flooded.shareEnded ?? ""), flooded);
  flooding.stop(true);
  await own("/api/collab/relay", "POST", { url: `ws://127.0.0.1:${apart.port}` });

  console.log("the group goes back while a share runs");
  const moved = await own<Status>("/api/collab/start", "POST", { allowEdit: false });
  const watcher = await released("Bob", at(moved.viewLink));
  await L.give(door, { "share-host": "typescript" });
  await until("the group to change hands", async () => (await L.reply("/api/collab/status")).by === "typescript");
  await until("the guest to be out", async () => watcher.ended.length);
  check("the share of this program ended with it", over(watcher), watcher.ended);
  await L.stop(door);
  apart.stop();
});

// The organization's list of relays holds for a link somebody else made.
const policy = join(import.meta.dir, "..", "..", "..", "..", "node_modules", ".cache", `lucid-share-policy-${process.pid}.json`);
await Bun.write(policy, JSON.stringify({ orgName: "Acme", collab: { allowedRelays: ["relay.example.invalid:443"] } }));
const managed = await lucid(() => "", { LUCID_MANAGED_CONFIG: policy });
asPackage(managed.root);
try {
  await managed.run(async () => {
    const door = await managed.start();
    const link = `ws://127.0.0.1:9/r/${"A".repeat(22)}.${"A".repeat(43)}`;
    const call = (path: string, body: object = {}): Promise<Answer> => managed.ask("POST", path, body).then((r) => r.json() as Promise<Answer>);
    const refused = (answer: Answer): boolean => !answer.ok && /not in the approved relay list \(Acme\)/.test(answer.error ?? "");
    const answer = await call("/api/collab/join", { link });
    check("a relay outside the organization's list is not dialed", refused(answer), answer);
    await call("/api/collab/relay", { url: "ws://127.0.0.1:9" });
    const start = await call("/api/collab/start", { allowEdit: true });
    check("nor hosted on", refused(start), start);
    const status = await managed.reply<{ active: boolean; relay: unknown; relayRefused?: string }>("/api/collab/status");
    check("the status says why", !status.data.active && status.data.relay === null && /approved relay list/.test(status.data.relayRefused ?? ""), status);
    for (const [path, body] of [["authorize-host", { wsBase: "ws://127.0.0.1:9" }], ["authorize-connect", { endpoint: "127.0.0.1:9" }]] as const) {
      const verdict = await call(`/api/collab/${path}`, body);
      check(`${path} refuses it too`, refused(verdict), verdict);
    }
    await managed.stop(door);
  });
} finally {
  await Bun.file(policy).delete();
}
