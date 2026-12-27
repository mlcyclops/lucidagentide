// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for prefer_p2p: seeded op scripts; the output is the log of every call and callback.
import { PreferP2PTransport, type P2PInner } from "../../../../desktop/collab/prefer_p2p.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  let seed = 41;
  const rand = (n: number) => { seed = (seed * 48271) % 2147483647; return seed % n; };
  for (let script = 0; script < 30; script++) {
    const log: string[] = [];
    const frame = (m: string) => ({ t: "error", message: m }) as never;
    const inner: P2PInner = {
      connect: () => void log.push("connect"),
      send: (f: any, peer) => void log.push(`p2p ${f.message} ${peer}`),
      close: () => void log.push("p2p close"),
    };
    const t = new PreferP2PTransport({ p2p: inner, targetPeer: 5, relaySend: (f: any, peer) => void log.push(`relay ${f.message} ${peer}`), onMode: (m) => void log.push(`mode ${m}`) });
    t.onOpen = () => void log.push("open");
    t.onFrame = (f: any, from) => void log.push(`frame ${f.message} ${from}`);
    t.onClose = (reason, again) => void log.push(`closed ${reason} ${again}`);
    const ops: string[] = [];
    const steps = 4 + rand(25);
    for (let i = 0; i < steps; i++) {
      const op = ["connect", "up", "down", "inbound", "send", "relay", "send", "close"][rand(i < 3 ? 1 : 8)]!;
      ops.push(op);
      if (op === "connect") t.connect();
      else if (op === "up") inner.onOpen?.();
      else if (op === "down") inner.onClose?.("gone", false);
      else if (op === "inbound") inner.onFrame?.(frame(`f${i}`), 0);
      else if (op === "send") t.send(frame(`f${i}`), 9);
      else if (op === "relay") t.relayDeliver(frame(`f${i}`), 5);
      else t.close();
      await new Promise<void>((r) => queueMicrotask(r));
      log.push(`mode is ${t.mode}`);
    }
    out.push({ ops, output: log });
  }
  return out;
}
