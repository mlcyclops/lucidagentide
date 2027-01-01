// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "voice" with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): every route of the group through the public port, who starts the server and writes the files, what
// the TypeScript engine still answers with them, a phone's clip over a relay on this machine, and the way to the
// TypeScript engine and back. whisper-server and curl are stand-ins. Home, data root and workspace are temporary folders
// and the agent is the house fake one. Run by hand like real_engine.ts, on Linux with the dictation port 9111 free:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_voice.ts BINARY'

import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer, type AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { importRoomKey } from "../../../../desktop/collab/crypto.ts";
import { CollabGuest } from "../../../../desktop/collab/guest.ts";
import { parseShareLink } from "../../../../desktop/collab/link.ts";
import { CollabSocket } from "../../../../desktop/collab/relay_client.ts";
import { check, lucid, until, type Door } from "./real_common.ts";

const SIZE = 41 * 1024 * 1024;
const WORDS = "words of the stand-in";

// The creator routes run Whistle only in the Creator build, so the front door is started as one.
const binary = process.argv[2];
if (!binary) throw new Error("usage: bun real_voice.ts <lucid-engine-rs>");
const wrap = mkdtempSync(join(tmpdir(), "lucid-real-voice-"));
process.argv[2] = join(wrap, "lucid-engine-rs");
writeFileSync(process.argv[2], `#!/bin/sh\nLUCID_BUILD_FLAVOR=creator exec ${JSON.stringify(binary)} "$@"\n`, { mode: 0o755 });

const L = await lucid(() => "");
const { root, home, ask, reply } = L;
const model = join(home, ".omp", "whisper", "ggml-tiny.en.bin");
const whistle = join(home, ".omp", "whistle");
const fetched = join(root, "fetched");
const servers = join(root, "servers");

/** curl as the front door calls it: it notes who asked for what and gives a model of the right size, else 404. */
writeFileSync(join(root, "bin", "curl"), `#!/bin/sh
for url; do :; done
echo "$PPID $url" >> ${JSON.stringify(fetched)}
case "$url" in
  *ggml-tiny.en.bin) printf 'HTTP/1.1 200 OK\\r\\ncontent-length: ${SIZE}\\r\\n\\r\\n'; head -c ${SIZE} /dev/zero ;;
  *) printf 'HTTP/1.1 404 Not Found\\r\\n\\r\\n' ;;
esac
`, { mode: 0o755 });
writeFileSync(join(root, "server.ts"), `
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
Bun.serve({ hostname: "127.0.0.1", port, fetch(req) {
  const path = new URL(req.url).pathname;
  if (path === "/health") return Response.json({ status: "ok" });
  if (path === "/inference") return Response.json({ text: ${JSON.stringify(WORDS)} });
  return new Response("", { status: 404 });
} });
require("node:fs").appendFileSync(${JSON.stringify(servers)}, process.pid + " " + process.ppid + "\\n");
`);
writeFileSync(join(root, "bin", "whisper-server"), `#!/bin/sh\nexec ${JSON.stringify(process.execPath)} ${JSON.stringify(join(root, "server.ts"))} "$@"\n`, { mode: 0o755 });

const lines = (file: string): string[] => (existsSync(file) ? readFileSync(file, "utf8").split("\n").filter(Boolean) : []);
/** The servers started so far: their process and the one that started them. */
const started = (): { pid: number; by: number }[] => lines(servers).map((l) => { const [pid, by] = l.split(" ").map(Number); return { pid: pid!, by: by! }; });
/** Who fetched each file that was asked for. */
const fetchers = (): number[] => lines(fetched).filter((l) => l.endsWith(".bin")).map((l) => Number(l.split(" ")[0]));
const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };
const gone = (pid: number) => until(`the end of ${pid}`, async () => !alive(pid));
const whole = (): boolean => existsSync(model) && statSync(model).size === SIZE;

interface Status { running: boolean; port: number; tiers: { tier: string; installed: boolean }[] }
interface Action { ok: boolean; tier?: string; reason?: string }
interface Settings { sttProvider: string; sttUrl: string }
interface Answer { ok: boolean; error?: string; data?: unknown }
const status = () => reply<Status>("/api/whisper/status");
const action = (what: "install" | "start" | "stop" | "remove") => reply<Action>(`/api/whisper/${what}`, "POST", { tier: "tiny" });
const CLIP = { audioB64: Buffer.from("RIFF0000WAVE").toString("base64"), mime: "audio/wav" };
/** An answer of the TypeScript engine, whether it is a yes or a no. */
const engine = async (method: string, path: string, body?: unknown): Promise<Answer> => {
  const r = await ask(method, path, body);
  const parsed = await r.json() as Answer; // the engine's own answer; each check reads it
  check(`${method} ${path} is answered by the engine: ${r.status} ${JSON.stringify(parsed).slice(0, 110)}`, r.status === 200 && r.headers.has("date"), parsed);
  return parsed;
};

/** A phone of an edit share: it sends one voice clip and nothing else, and leaves. */
async function phoneClip(link: string): Promise<void> {
  const parsed = parseShareLink(link);
  const socket = new CollabSocket({ wsUrl: `${parsed.relay}/r/${parsed.roomId}`, role: "guest", key: await importRoomKey(parsed.key) });
  const welcome = Promise.withResolvers<boolean>();
  const guest = new CollabGuest(socket, { name: "phone", writeToken: parsed.writeToken }, { onWelcome: (w) => welcome.resolve(w.readOnly), onError: (m) => welcome.reject(new Error(m)) });
  guest.start();
  check("the phone may drive the share", !(await welcome.promise));
  check("its clip is sent", guest.sendPrompt("", undefined, { b64: CLIP.audioB64, mime: CLIP.mime }));
  const prompt = await until("the transcript in the host's inbox", async () => ((await reply<{ prompt: { text: string } | null }>("/api/collab/guest-inbox")).data.prompt));
  check("the TypeScript engine transcribed the phone's clip", prompt.text === WORDS, prompt);
  guest.leave();
}

await L.run(async () => {
  console.log("the start");
  let door: Door = await L.start();
  await until("the model", async () => whole());
  check("the front door fetched the model the first clip needs", fetchers().length === 1 && fetchers()[0] === door.pid, lines(fetched));
  check("no server runs before a clip, from neither engine", started().length === 0, started());

  console.log("\nthe routes of the group, through the public port");
  const first = await status();
  check("status is the front door's own", first.by === "rust" && !first.data.running && first.data.tiers[0]?.installed, first);
  const removed = await action("remove");
  check("remove is the front door's own", removed.by === "rust" && removed.data.ok && !existsSync(model), removed);
  const installed = await action("install");
  check("install is the front door's own, and it writes the file", installed.by === "rust" && installed.data.ok && whole() && fetchers().length === 2 && fetchers()[1] === door.pid, [installed, lines(fetched)]);

  const clip = await reply<{ text: string; note: string }>("/api/transcribe", "POST", CLIP);
  check("a clip is transcribed by the TypeScript engine", clip.by === "typescript" && clip.data.text === WORDS, clip);
  const [server] = started();
  check("on a server the front door started for it", started().length === 1 && server!.by === door.pid, [started(), door.pid]);
  const settings = await reply<Settings>("/api/voice-settings");
  check("and pointed the STT at, through the owner of the settings", settings.by === "rust" && settings.data.sttUrl === "http://127.0.0.1:9111", settings);
  const up = await status();
  check("status says it runs", up.data.running && up.data.port === 9111, up);
  const loaded = await ask("POST", "/api/whisper/remove", { tier: "tiny" });
  const why = await loaded.json() as Answer; // the front door's own answer; the check reads it
  check("the loaded model is not removed, and the front door says so", !loaded.headers.has("date") && !why.ok && why.error === "The tiny model is loaded by the running server - stop it first." && whole(), why);
  // A server of the user's own on this computer: a clip leaves it named for as long as it accepts.
  const own = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => Response.json({ text: "words of the user's server" }) });
  const theirUrl = `http://127.0.0.1:${own.port}`;
  await reply<Settings>("/api/voice-settings", "POST", { sttUrl: theirUrl });
  const kept = await reply<{ text: string }>("/api/transcribe", "POST", CLIP);
  check("a clip leaves the user's own server named", kept.data.text === "words of the user's server" && (await reply<Settings>("/api/voice-settings")).data.sttUrl === theirUrl, kept);
  await own.stop(true);
  const moved = await reply<{ text: string }>("/api/transcribe", "POST", CLIP);
  check("and points at its own once that one accepts no more", moved.data.text === WORDS && (await reply<Settings>("/api/voice-settings")).data.sttUrl === "http://127.0.0.1:9111", moved);
  check("on the server that was up", started().length === 1, started());
  const stopped = await action("stop");
  check("stop is the front door's own", stopped.by === "rust" && stopped.data.ok, stopped);
  await gone(server!.pid);
  const start = await action("start");
  check("start is the front door's own, with a server of its own", start.by === "rust" && start.data.ok && started().length === 2 && started()[1]!.by === door.pid, [start, started()]);

  const voices = await reply<{ engines: { id: string }[] }>("/api/voices");
  check("voices are listed by the TypeScript engine", voices.by === "typescript" && voices.data.engines.length > 0, voices.data.engines.map((e) => e.id));
  const spoken = await reply<{ audioB64: string | null; note: string }>("/api/tts/speak", "POST", { text: "hello" });
  check("speech is answered by the TypeScript engine", spoken.by === "typescript" && spoken.data.note.length > 0, spoken);

  console.log("\nthe engine itself");
  for (const path of ["/api/whisper/status", "/api/voices"]) {
    const direct = await L.direct(path);
    check(`refuses ${path} to all but the front door`, direct.status === 409 && (await direct.text()).includes('"not_owner"'));
  }

  console.log("\nwhat the TypeScript engine does with the group's modules");
  check("a chat turn, which reads the voice settings", (await (await ask("POST", "/api/chat", { text: "hello" })).text()).includes('"done"'));
  // The brief's audio is the front door's own, as `reports` is, and it has the engine speak each turn.
  const audio = await ask("POST", "/api/brief/audio", { provider: "local-tts" });
  const said = await audio.json() as Answer; // the front door's own answer; the check reads it
  check("the brief's audio is spoken by the engine for the front door", !audio.headers.has("date") && said.error?.includes("Kokoro") === true, said);
  const music = await engine("POST", "/api/kgw/music", { prompt: "a slow waltz" });
  check("music asks for its key", music.error?.includes("ElevenLabs") === true, music);
  await engine("POST", "/api/creator/avatar/render", {});
  // No Whistle files anywhere: the front door asks for them, gets none, and the engine may not fetch them.
  const probe = await ask("POST", "/api/creator/probe", { providerId: "whistle" });
  const probed = await probe.json() as { data: { registry: { providers: { id: string; state: string; detail: string }[] } } }; // the engine's registry
  const seen = probed.data.registry.providers.find((p) => p.id === "whistle");
  check("a probe without the files is answered", probe.status === 200 && seen !== undefined && seen.state !== "ready", seen);
  const align = await ask("POST", "/api/creator/align", { trackId: "none" });
  check("align without them is answered: the group is the Rust engine's", align.status === 409 && (await align.text()).includes('"not_owner"'));
  check("the front door asked for Whistle's files", lines(fetched).some((l) => l.includes("needle.js") && l.startsWith(`${door.pid} `)), lines(fetched));
  check("and nobody wrote one", !existsSync(whistle) || readdirSync(whistle).length === 0);
  // Files that are there are the engine's to read.
  mkdirSync(whistle, { recursive: true });
  for (const name of ["needle.js", "needle.wasm", "whistle.cact"]) writeFileSync(join(whistle, name), "not the pinned one");
  await engine("POST", "/api/creator/probe", { providerId: "whistle" });
  const refused = await engine("POST", "/api/creator/align", { trackId: "none" });
  check("align reads them and says what is wrong", !refused.ok && refused.error?.includes("needle.js") === true, refused);

  console.log("\na phone's clip over a relay on this machine");
  check("the server is stopped first", (await action("stop")).data.ok);
  await gone(started().at(-1)!.pid);
  // A start after a stop is the user's: the share brings a server again.
  check("and switched on again", (await action("start")).data.ok && (await action("stop")).data.ok === true);
  const listener = createServer();
  const listening = Promise.withResolvers<void>();
  listener.listen(0, "127.0.0.1", listening.resolve);
  await listening.promise;
  const relayPort = (listener.address() as AddressInfo).port; // a TCP server that listens has this shape
  listener.close();
  await engine("POST", "/api/collab/relay/serve", { enabled: true, host: "127.0.0.1", port: relayPort });
  await L.stop(door);
  door = await L.start();
  await engine("POST", "/api/collab/relay/serve", { enabled: true, host: "127.0.0.1", port: relayPort });
  const before = started().length;
  const share = await reply<{ fullLink: string }>("/api/collab/start", "POST", { allowEdit: true });
  await until("the server of the share", async () => started().length > before && (await status()).data.running);
  check("a share that guests may drive brings the server up, from the front door", started().length === before + 1 && started().at(-1)!.by === door.pid, [started(), door.pid]);
  await phoneClip(share.data.fullLink);
  const ended = await reply("/api/collab/stop", "POST", {});
  check("and the share is ended by the front door, which hosts it", ended.by === "rust", ended);

  console.log("\nthe way to the TypeScript engine");
  const mine = started().at(-1)!.pid;
  await L.give(door, { voice: "typescript" });
  const back = await until("the engine to answer", async () => { const r = await status(); return r.by === "typescript" ? r : null; });
  await gone(mine);
  check("the front door's server has ended, and the engine reads the model it wrote", !back.data.running && back.data.tiers[0]?.installed, back);
  const theirs = await action("start");
  const its = started().at(-1)!;
  check("the engine starts a server of its own", theirs.by === "typescript" && theirs.data.ok && its.by !== door.pid && alive(its.pid), [theirs, its]);
  await action("stop");
  await gone(its.pid);
  const dropped = await action("remove");
  check("and removes the model", dropped.by === "typescript" && dropped.data.ok && !existsSync(model), dropped);

  console.log("\nand back");
  const fetches = fetchers().length;
  await L.give(door, {});
  await until("the front door to answer", async () => (await status()).by === "rust");
  await until("the engine", async () => (await ask("GET", "/api/health")).ok);
  await until("the model again", async () => whole());
  check("the front door fetches what the engine removed", fetchers().length === fetches + 1 && fetchers().at(-1) === door.pid, lines(fetched));
  check("a clip is transcribed again", (await reply<{ text: string }>("/api/transcribe", "POST", CLIP)).data.text === WORDS);
  const last = started().at(-1)!;
  check("on a server of the front door", last.by === door.pid && alive(last.pid), [last, door.pid]);
  await L.stop(door);
  await gone(last.pid);
  check("which ends with it", !alive(last.pid));
}).finally(() => rmSync(wrap, { recursive: true, force: true }));
