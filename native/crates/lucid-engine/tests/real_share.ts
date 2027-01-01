// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Sharing a session before the REAL engine (desktop/dev.ts), over the relay that engine serves on this machine: the
// TypeScript engine hosts and this program is the guest. Run with: bun real_share.ts <lucid-engine-rs>

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseShareLink } from "../../../../desktop/collab/link.ts";
import { asPackage, check, freePort, lucid, until } from "./real_common.ts";

interface Line { kind?: string; type?: string; reason?: string; readOnly?: boolean; [k: string]: unknown }
interface Share { fullLink: string; viewLink: string }

const L = await lucid((root) => {
  const steps = join(root, "home", "steps.json");
  writeFileSync(steps, JSON.stringify({ chat: true, models: { offered: ["p/one"] }, prompts: { hello: [{ chunk: "good day" }] } }));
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

await L.run(async () => {
  const door = await L.start();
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
  await L.stop(door);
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
    const answer = await managed.ask("POST", "/api/collab/join", { link }).then((r) => r.json()) as Answer;
    check("a relay outside the organization's list is not dialed", !answer.ok && /not in the approved relay list \(Acme\)/.test(answer.error ?? ""), answer);
    await managed.stop(door);
  });
} finally {
  await Bun.file(policy).delete();
}
