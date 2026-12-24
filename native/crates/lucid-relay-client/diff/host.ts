// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for host: seeded op scripts on the original CollabHost over a mock transport; the output
// of each op is every frame sent and every callback made.
import { CollabHost } from "../../../../desktop/collab/host.ts";

const TOKEN = new Uint8Array(16).fill(7);
const TOKEN_B64 = Buffer.from(TOKEN).toString("base64url");
const LANE_TURNS: Record<string, unknown[]> = {
  "lane-1": [{ role: "user", text: "task" }, { role: "assistant", text: "did", thinking: "t", error: "boom" }, { role: "assistant", text: "wip", live: true }],
};

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 5;
  const rand = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;
  const words = ["", " ", "go", "é 🦀", "l1\nl2", "  padded  "];
  const names = ["bob", "", "  a\tb  ", "c\u0001d\u007f", "ünïcode\u00a0\u2028name", "🦀".repeat(40), "n".repeat(60)];
  const options = { models: [{ value: "m1", name: "One" }, { value: "m2", name: "Two" }], activeModel: "m2", workspaces: [{ id: "w1", name: "repo", isGit: true }], activeWorkspaceId: "w1" };
  const events = () => [
    { type: "token", text: pick(words) }, { type: "thinking", text: pick(words) },
    { type: "tool", id: pick(["c1", "c2", ""]), name: pick(["edit", "bash", "write"]), detail: pick(words), code: pick([undefined, { path: "a.ts", oldText: "a\n", newText: "b\nc\n" }, { path: "b", content: "x\ny\n" }, { path: "p", patch: "@@\n-a\n+b\n" }]), input: pick([undefined, "i"]), intent: pick([undefined, "why"]) },
    { type: "tool-meta", id: pick(["c1", "c2", "nope", ""]), ok: pick([true, false, undefined]), elapsedMs: pick([3, 2.5, undefined]) },
    { type: "block", tool: "bash", reason: pick(words), severity: "high", findings: "" },
    { type: "done", text: pick(words) }, { type: "no-response", model: "m" },
    { type: "usage", used: rand(300), size: pick([0, 200, 7]), cost: 0 }, { type: "progress", text: "p" },
  ];
  const guestFrames = () => [
    { t: "hello", protocol: pick([1, 1, 1, 1, 2]), name: pick(names), writeToken: pick([TOKEN_B64, TOKEN_B64, "nope", undefined]), since: pick([undefined, 0, 1, 3, 9, -1, 1.5]) },
    { t: "watch", target: pick(["lane-1", "lane-2", "master", "", " lane-1 "]) },
    { t: "prompt", text: pick(words), images: pick([undefined, [], ["data:image/png;base64,QQ=="]]), audio: pick([undefined, { b64: "QUJD", mime: "audio/wav" }, { b64: "!", mime: "audio/wav" }]), sttSource: pick([undefined, "host", "device-cloud", "device-local", "junk"]) },
    { t: "abort" }, { t: "set-model", value: pick(["m1", "m2", "zz", ""]) }, { t: "set-workspace", id: pick(["w1", "w9"]) },
    { t: "fleet-prompt", laneId: pick(["l1", ""]), text: pick(words) }, { t: "fleet-stop", laneId: pick(["l1", ""]) },
    { t: "fleet-answer", laneId: pick(["l1", ""]), askId: pick([undefined, "a1", "gone", 7]), allow: pick([true, false, "yes"]), scope: pick([undefined, "once", "session", "forever"]) },
    { t: "interject", target: pick(["master", "l1", ""]), text: pick(words) },
    { t: "welcome" },
  ];
  for (let script = 0; script < 24; script++) {
    let log: unknown[] = [];
    let frameSink: ((f: unknown, peer: number) => void) | undefined;
    let controlSink: ((m: unknown) => void) | undefined;
    let posture: unknown = null;
    const transport = {
      set onFrame(f: any) { frameSink = f; }, set onControl(f: any) { controlSink = f; },
      connect() {}, close() { log.push(["closed"]); },
      send(frame: unknown, targetPeer = 0) { log.push(["send", targetPeer, JSON.parse(JSON.stringify(frame))]); },
    };
    const write = script % 4 !== 3;
    const limit = pick([undefined, 2, 3]);
    const initial = pick([null, options]);
    const who = (g: any) => [g.peerId, g.name, g.access];
    const hostName = pick(["alice", ""]);
    const host = new CollabHost(transport as never, {
      header: { sessionId: "s", title: "t", model: "m1", hostName, startedAt: 1000 },
      writeToken: TOKEN, allowGuestWrite: write, ...(limit ? { transcriptLimit: limit } : {}), options: initial,
      posture: () => { if (posture === null) throw new Error("unknown"); return posture as never; },
      laneTranscript: (lane) => structuredClone(LANE_TURNS[lane] ?? []) as never,
      onGuestPrompt: (text, g, images, audio, stt) => log.push(["prompt", who(g), text, images ?? [], audio ?? null, stt ?? null]),
      onGuestAbort: (g) => log.push(["abort", who(g)]),
      onGuestSetModel: (v, g) => log.push(["model", who(g), v]),
      onGuestSetWorkspace: (v, g) => log.push(["workspace", who(g), v]),
      onGuestFleetPrompt: (l, t, g) => log.push(["fleet-prompt", who(g), l, t]),
      onGuestFleetStop: (l, g) => log.push(["fleet-stop", who(g), l]),
      onGuestFleetAnswer: (l, ask, a, s, g) => { log.push(["fleet-answer", who(g), l, ask, a, s ?? null]); return ask === "gone" ? "changed" : undefined; },
      onGuestInterject: (t, x, g) => log.push(["interject", who(g), t, x]),
      onParticipant: (kind, g) => log.push([kind, who(g)]),
    });
    host.start();
    const editors = new Set<number>();
    const ops: unknown[] = [];
    const output: unknown[] = [];
    const steps = 20 + rand(30);
    for (let i = 0; i < steps; i++) {
      log = [];
      const peer = 1 + rand(3);
      const kind = rand(20);
      let op: any;
      if (kind < 2) op = { op: "userTurn", text: pick(words), from: pick([null, "bob", ""]) };
      else if (kind < 7) op = { op: "event", event: JSON.parse(JSON.stringify(pick(events()))), lane: pick([null, null, null, "lane-1", ""]) };
      else if (kind < 16) op = { op: "guest", peer, frame: JSON.parse(JSON.stringify(kind < 10 ? guestFrames()[0] : pick(guestFrames()))) };
      else if (kind < 17) op = { op: "left", peer };
      else if (kind < 18) op = { op: "options", options: pick([null, options]) };
      else if (kind < 19 || i < 15) op = { op: "posture", value: pick([null, { cui: true, lockdown: true }, { cui: false, lockdown: true }]) };
      else op = { op: "stop", reason: "bye now" };
      // An edit guest's later hellos carry the token too: the port reads one without it in its own way.
      if (op.op === "guest" && op.frame.t === "hello" && op.frame.protocol === 1) {
        if (editors.has(op.peer)) op.frame.writeToken = TOKEN_B64;
        if (write && op.frame.writeToken === TOKEN_B64) editors.add(op.peer);
      } else if (op.op === "left") editors.delete(op.peer);
      ops.push(op);
      if (op.op === "userTurn") host.pushUserTurn(op.text, op.from ?? undefined);
      else if (op.op === "event") host.pushEvent(op.event, op.lane ?? undefined);
      else if (op.op === "guest") frameSink!(structuredClone(op.frame), op.peer);
      else if (op.op === "left") controlSink!({ t: "peer-left", peer: op.peer });
      else if (op.op === "options") host.setOptions(op.options);
      else if (op.op === "posture") posture = op.value;
      else host.stop(op.reason);
      log.push(["count", host.participantCount, host.laneWatched("lane-1")]);
      output.push(log);
    }
    out.push({ hostName, write, limit: limit ?? null, options: initial, ops, output });
  }
  return out;
}
