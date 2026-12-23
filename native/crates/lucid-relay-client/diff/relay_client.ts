// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for relay_client: what each close code does, anonymous and gated, on a mock socket.
import { CollabSocket } from "../../../../desktop/collab/relay_client.ts";
import { importRoomKey } from "../../../../desktop/collab/crypto.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const key = await importRoomKey(new Uint8Array(32).fill(3));
  const settle = () => new Promise<void>((r) => setTimeout(r, 0));
  for (const code of [1000, 1001, 1006, 1011, 4000, 4001, 4002, 4004, 4009, 4029, 4401, 4403, 4429, 4500]) {
    for (const reason of ["", "because"]) {
      const closes: unknown[] = [];
      let ws: any;
      const socket = new CollabSocket({
        wsUrl: "ws://d/r/x", role: "guest", key, keepaliveMs: 0, maxConnectionMs: 0, jitter: () => 0.5,
        wsFactory: (url) => (ws = { url, binaryType: "", readyState: 0, send() {}, close() {}, onopen: null, onmessage: null, onerror: null, onclose: null }),
      });
      socket.onClose = (why, again) => closes.push([why, again]);
      socket.connect();
      ws.readyState = 1;
      ws.onopen();
      ws.onclose({ code, reason });
      await settle();
      out.push({ code, reason, url: ws.url, closes: [...closes], closed: socket.isClosed });
      socket.close();
      await settle();
    }
  }
  return out;
}
