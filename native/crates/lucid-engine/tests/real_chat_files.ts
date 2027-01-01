// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group chat-files, the archive and delete routes of the group history, the record of a skill activation and the
// push of an agent to n8n, with the front door owning them as the built-in table says, before the REAL engine
// (desktop/dev.ts). Then their groups go back to the engine. Run by hand like real_engine.ts:
//
//   bun native/crates/lucid-engine/tests/real_chat_files.ts BINARY

import { existsSync, mkdirSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { home, ws, port, ask, reply } = L;
const UI = "ui".padEnd(64, "0");

writeFileSync(join(ws, "notes.txt"), "hello");
writeFileSync(join(ws, "clip.mp4"), "0123456789");
const sessions = join(home, ".omp", "agent", "sessions", "-ws");
mkdirSync(sessions, { recursive: true });
const transcript = (id: string, cwd = ws): string => {
  const file = join(sessions, `2026_${id}.jsonl`);
  writeFileSync(file, [
    { type: "session", version: 3, id, cwd },
    { type: "message", message: { role: "user", content: "hi" } },
    { type: "message", message: { role: "assistant", content: "ho", usage: { input: 1 } } },
  ].map((l) => JSON.stringify(l)).join("\n") + "\n");
  return file;
};
const archived = (file: string): string => file.replace(`${join("agent", "sessions")}`, join("agent", "sessions-archive"));

type Link = { path?: string; media?: string; outside?: boolean; preview?: boolean; error?: string };
const media = (params: Record<string, string>, range?: string, token = UI): Promise<Response> =>
  fetch(`http://127.0.0.1:${port}/api/chat/media?${new URLSearchParams({ ...params, t: token })}`, { headers: range ? { range } : {}, signal: AbortSignal.timeout(60_000) });

type Done = { ok: boolean; error?: string };
type Rule = { policy: { auto: boolean; days: number; spokeDays: number }; wouldArchive: number; lastRun: { at: number; archived: number } | null };

await L.run(async () => {
  const door = await L.start();

  const text = await reply<Link>("/api/chat/file-link", "POST", { href: "notes.txt" });
  check("a file link is Rust's", text.by === "rust" && text.data.preview === true && text.data.path === join(ws, "notes.txt"), text);
  const clip = await reply<Link>("/api/chat/file-link", "POST", { href: "clip.mp4" });
  check("a clip is media", clip.data.media === "video/mp4" && clip.data.outside === false, clip);
  const part = await media({ href: "clip.mp4", path: clip.data.path! }, "bytes=2-4");
  check("the player gets a part by the token in its address", part.status === 206 && part.headers.get("content-range") === "bytes 2-4/10" && await part.text() === "234", part.status);
  const whole = await media({ href: "clip.mp4", path: clip.data.path! });
  check("and the whole", whole.status === 200 && whole.headers.get("content-length") === "10" && await whole.text() === "0123456789", whole.status);
  const stranger = await media({ href: "clip.mp4", path: clip.data.path! }, undefined, "no".padEnd(64, "1"));
  check("another token gets nothing", stranger.status === 403, stranger.status);
  check("another path gets nothing", (await media({ href: "clip.mp4", path: join(ws, "notes.txt") })).status === 403);
  const gone = await reply<Link>("/api/chat/file-link", "POST", { href: "notes.txt", laneId: "no-such-agent" });
  check("a closed agent has no folder", gone.data.error === "This chat has no active workspace.", gone);

  const spawned = await reply<unknown>("/api/fleet/spawn", "POST", { name: "one", cwd: ws });
  check("an agent is started", spawned.by === "typescript", spawned);
  const lane = await until("the agent", async () => (await reply<{ lanes: { id: string; sessionId: string | null }[] }>("/api/fleet/status")).data.lanes[0]);
  const there = await reply<Link>("/api/chat/file-link", "POST", { href: "notes.txt", laneId: lane.id });
  check("a link of an agent is read in its folder", there.by === "rust" && there.data.path === join(ws, "notes.txt"), there);

  const one = transcript("s-one");
  const put = await reply<Done>("/api/session/archive", "POST", { id: "s-one" });
  check("a session is archived", put.by === "rust" && put.data.ok && !existsSync(one) && existsSync(archived(one)), put);
  const del = await reply<Done>("/api/session/delete", "POST", { id: "s-one" });
  check("and deleted out of the archive", del.by === "rust" && del.data.ok && !existsSync(archived(one)), del);
  const other = transcript("s-other", join(home, "elsewhere"));
  const refused = await reply<Done>("/api/session/delete", "POST", { id: "s-other" });
  check("not one of another workspace", !refused.data.ok && refused.data.error === "session belongs to another workspace" && existsSync(other), refused);

  const old = transcript("s-old");
  utimesSync(old, new Date(2020, 0, 1), new Date(2020, 0, 1));
  const rule = await reply<Rule>("/api/sessions/archive-policy", "POST", { auto: true, days: 100, spokeDays: 100 });
  check("the rule is saved and counted", rule.by === "rust" && rule.data.policy.days === 100 && rule.data.wouldArchive === 1 && existsSync(old), rule);
  const ran = await reply<Rule["lastRun"]>("/api/sessions/archive-now", "POST", {});
  check("one pass puts the old one away", ran.by === "rust" && ran.data!.archived === 1 && !existsSync(old), ran);
  const after = await reply<Rule>("/api/sessions/archive-policy");
  check("the panel shows that pass", after.data.lastRun?.at === ran.data!.at && after.data.wouldArchive === 0, after);

  const used = await reply<{ recorded: boolean }>("/api/skill/activated", "POST", { command: "/x", name: "a-skill", source: "project", secret: "not kept" });
  const events = (): Record<string, string>[] => readFileSync(join(home, ".omp", "lucid-events.ndjson"), "utf8").trim().split("\n").map((l) => JSON.parse(l));
  const activations = (): Record<string, string>[] => events().filter((e) => e.event === "skill_activated");
  check("an activation is recorded by Rust", used.by === "rust" && activations().length === 1 && activations()[0]!.name === "a-skill" && !("secret" in activations()[0]!), activations());
  const spec = { spec_version: 1, spec_id: "live", name: "Live agent", description: "d", mode: "build", selfEdit: "off", created_at: 1, updated_at: 1, tools: [], egress: [], secrets: [], nodes: [{ id: "n1", kind: "prompt", label: "T", prompt: "p" }], edges: [] };
  const push = async (): Promise<{ by: string; body: unknown }> => {
    const r = await ask("POST", "/api/agent/n8n-push", { spec });
    return { by: r.headers.has("date") ? "typescript" : "rust", body: await r.json() };
  };
  const pushed = await push();
  check("a push without the add-on is refused by Rust", pushed.by === "rust" && JSON.stringify(pushed.body).includes("enterprise add-on"), pushed);

  await L.give(door, { "chat-files": "typescript", history: "typescript", skills: "typescript", "agent-builder": "typescript" });
  await until("the engine's turn", async () => (await reply("/api/sessions/archive-policy")).by === "typescript");
  const theirs = await reply<Rule>("/api/sessions/archive-policy");
  check("the engine reads the saved rule", theirs.data.policy.auto && theirs.data.policy.days === 100, theirs);
  const link = await reply<Link>("/api/chat/file-link", "POST", { href: "clip.mp4" });
  check("the engine answers the link alike", link.by === "typescript" && Bun.deepEquals(link.data, clip.data), link);
  const again = await media({ href: "clip.mp4", path: clip.data.path! }, "bytes=2-4");
  check("and the same part", again.status === 206 && await again.text() === "234", again.status);
  await reply("/api/skill/activated", "POST", { command: "/x", name: "a-skill", source: "project" });
  const [ours, theirsEvent] = activations();
  check("the engine writes the same event", activations().length === 2 && Bun.deepEquals(Object.keys(ours!), Object.keys(theirsEvent!)) && theirsEvent!.session_id === ours!.session_id, activations());
  const theirPush = await push();
  check("and answers the push alike", theirPush.by === "typescript" && Bun.deepEquals(theirPush.body, pushed.body), { theirPush, pushed });
  await L.stop(door);
});
