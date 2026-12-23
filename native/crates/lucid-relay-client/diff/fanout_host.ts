// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for fanout_host: seeded op scripts on the original TS with mock pipes; the output is
// the log of everything the fan-out did.
import { FanoutHostTransport, type GuestLink } from "../../../../desktop/collab/fanout_host.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 17;
  const rand = (n: number) => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  for (let script = 0; script < 30; script++) {
    const log: string[] = [];
    const links: GuestLink[] = [];
    const peers: number[] = [];
    const fan = new FanoutHostTransport({
      makeGuest: (peer) => {
        const link: GuestLink = {
          transport: {
            connect: () => void log.push(`connect ${peer}`),
            send: (f: any) => void log.push(`send ${peer} ${f}`),
            close: () => void log.push(`close ${peer}`),
          },
          deliverRelay: (f: any, from) => void log.push(`relay ${peer} ${f} ${from}`),
          deliverSignal: () => void log.push(`signal ${peer}`),
        };
        links.push(link);
        current.set(peer, link);
        peers.push(peer);
        return link;
      },
    });
    fan.onFrame = (f: any, from) => void log.push(`frame ${f} ${from}`);
    fan.onControl = (m: any) => void log.push(`control ${m.t} ${m.peer}`);
    fan.onClose = (reason, again) => void log.push(`closed ${reason} ${again}`);
    const ops: unknown[] = [];
    // Pipes torn down by a leave. The port drops their frames (tests/ts_fanout_host.rs), so none is emitted.
    const gone = new Set<GuestLink>();
    const current = new Map<number, GuestLink>();
    const steps = 5 + rand(40);
    for (let i = 0; i < steps; i++) {
      const peer = rand(4);
      const frame = `f${i}`;
      const kind = rand(20);
      if (kind < 4) { ops.push({ op: "join", peer }); fan.onRelayControl({ t: "peer-joined", peer } as never); }
      else if (kind < 7) { ops.push({ op: "leave", peer }); const left = current.get(peer); if (left) gone.add(left); fan.onRelayControl({ t: "peer-left", peer } as never); }
      else if (kind < 8) { ops.push({ op: "roomClosed" }); fan.onRelayControl({ t: "room-closed" } as never); }
      else if (kind < 12) { ops.push({ op: "send", frame, peer }); fan.send(frame as never, peer); }
      else if (kind < 14) { ops.push({ op: "session", frame, peer }); fan.onRelaySession(frame as never, peer); }
      else if (kind < 15) { ops.push({ op: "signal", peer }); fan.onRelaySignal({ t: "bye" } as never, peer); }
      else if (kind < 19) {
        // A frame arriving on a pipe no guest has left.
        if (!links.length) continue;
        const index = rand(links.length);
        if (gone.has(links[index]!)) continue;
        ops.push({ op: "emit", index, frame, peer });
        links[index]!.transport.onFrame?.(frame as never, peer);
      }
      else { ops.push({ op: "close" }); fan.close(); }
      log.push(`count ${fan.guestCount}`);
    }
    out.push({ ops, output: log });
  }
  return out;
}
