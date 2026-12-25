// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for guest: seeded op scripts on the original CollabGuest over a mock transport; the
// output of each op is every frame sent, the return value and the view.
import { CollabGuest } from "../../../../desktop/collab/guest.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 23;
  const rand = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;
  const words = ["", " ", "go", "é 🦀", "  padded  "];
  const options = { models: [{ value: "m1", name: "One" }], activeModel: "m1", workspaces: [{ id: "w1", name: "repo", isGit: false }], activeWorkspaceId: null };
  const header = { sessionId: "s", title: "t", model: "m1", hostName: "h", startedAt: 5 };
  const person = { peerId: 2, name: "bob", role: "guest", access: "view" };
  const turn = (i: number) => ({ role: pick(["user", "assistant"]), text: `t${i}`, ...(rand(5) ? { seq: i } : {}), ...(rand(8) === 0 ? { live: true } : {}) });
  const posture = () => pick([undefined, { cui: false, lockdown: true }, { cui: false, lockdown: false }, { cui: true, lockdown: true }]);
  const hostFrame = (): any => pick([
    () => { const from = rand(6); return { t: "welcome", protocol: 1, header, transcript: Array.from({ length: rand(4) }, (_, i) => turn(from + i)), participants: [person], readOnly: rand(3) === 0, posture: posture(), since: pick([undefined, undefined, 1, 3]) }; },
    () => ({ t: "event", event: pick([{ type: "token", text: "x" }, { type: "done", text: pick(words) }, { type: "no-response", model: "m" }, { type: "usage", used: rand(300), size: pick([0, 200, 7]), cost: 0 }]), seq: pick([undefined, rand(9)]), lane: pick([undefined, undefined, "l1", ""]) }),
    () => ({ t: "state", participants: [person], model: pick(["m1", "m2"]), contextPct: pick([null, 40]), posture: posture() }),
    () => ({ t: "options", options }),
    () => ({ t: "user-turn", text: pick(words), from: "alice", seq: pick([undefined, rand(12)]) }),
    () => ({ t: "bye", reason: pick(["", "over"]) }),
    () => ({ t: "error", message: "no" }),
    () => ({ t: "lane-sync", lane: "l1", transcript: [{ role: "user", text: "x" }] }),
  ].slice(0, rand(30) === 0 ? 8 : 5))();
  for (let script = 0; script < 20; script++) {
    let sent: unknown[] = [];
    let onOpen: () => void, onFrame: (f: unknown, p: number) => void, onClose: (r: string, again: boolean) => void;
    const transport = {
      set onOpen(f: any) { onOpen = f; }, set onFrame(f: any) { onFrame = f; }, set onClose(f: any) { onClose = f; },
      connect() { onOpen(); }, close() { sent.push("closed"); },
      send(frame: unknown) { sent.push(JSON.parse(JSON.stringify(frame))); },
    };
    const full = script % 2 === 0;
    const guest = new CollabGuest(transport as never, { name: "n", writeToken: full ? new Uint8Array(16).fill(7) : null });
    const seedSince = pick([0, 0, 2, 7.9, -1]);
    guest.seedSince(seedSince);
    guest.start();
    const started = sent;
    const ops: unknown[] = [];
    const output: unknown[] = [];
    const steps = 20 + rand(30);
    for (let i = 0; i < steps; i++) {
      sent = [];
      const kind = rand(20);
      let op: any;
      if (kind < 9) op = { op: "host", frame: JSON.parse(JSON.stringify(hostFrame())) };
      else if (kind < 10) op = { op: "open" };
      else if (kind < 11) op = { op: "drop", reason: pick(["", "net"]), again: rand(8) !== 0 };
      else if (kind === 11 && rand(6) === 0) op = { op: "leave", reason: "done" };
      else op = { op: "call", name: pick(["sendPrompt", "watch", "abort", "setModel", "setWorkspace", "fleetPrompt", "fleetStop", "fleetAnswer", "interject"]), a: pick(["", "m1", "w1", "l1", "master", "zz"]), b: pick(words), flag: rand(2) === 0 };
      ops.push(op);
      let result: unknown = null;
      if (op.op === "host") onFrame!(structuredClone(op.frame), 0);
      else if (op.op === "open") onOpen!();
      else if (op.op === "drop") onClose!(op.reason, op.again);
      else if (op.op === "leave") guest.leave(op.reason);
      else if (op.name === "sendPrompt") result = guest.sendPrompt(op.b, op.flag ? ["data:x", ""] : undefined, undefined, op.flag ? "host" : undefined);
      else if (op.name === "watch") result = guest.watch(op.a);
      else if (op.name === "abort") result = guest.abort();
      else if (op.name === "setModel") result = guest.setModel(op.a);
      else if (op.name === "setWorkspace") result = guest.setWorkspace(op.a);
      else if (op.name === "fleetPrompt") result = guest.fleetPrompt(op.a, op.b);
      else if (op.name === "fleetStop") result = guest.fleetStop(op.a);
      else if (op.name === "fleetAnswer") result = guest.fleetAnswer(op.a, op.b, op.flag, op.flag ? "session" : undefined);
      else result = guest.interject(op.a, op.b);
      output.push(JSON.parse(JSON.stringify({ sent, result, view: guest.view(), since: guest.since(), posture: guest.posture(), watching: guest.watching() })));
    }
    out.push({ full, seedSince, started, ops, output });
  }
  return out;
}
