// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// One end of a share, run by tests/interop_ts.rs: the original CollabSocket with CollabHost or CollabGuest.
// Its WebSocket is stdio, one JSON object per line; the Rust test is the relay.
//   bun interop_peer.ts <host|guest> <room key base64> <write token base64>

import { plugin } from "bun";

// The one runtime import from outside the repository; stubbed so no package is installed to run this.
plugin({
  name: "pi-wire",
  setup(build) {
    build.module("@oh-my-pi/pi-wire", () => ({
      exports: { ROOM_KEY_BYTES: 32, WRITE_TOKEN_BYTES: 16, ENVELOPE_HEADER_LENGTH: 4 },
      loader: "object",
    }));
  },
});

const { importRoomKey } = await import("../../../../desktop/collab/crypto.ts");
const { CollabSocket } = await import("../../../../desktop/collab/relay_client.ts");
const { CollabHost } = await import("../../../../desktop/collab/host.ts");
const { CollabGuest } = await import("../../../../desktop/collab/guest.ts");

type Line = Record<string, unknown>;
const say = (line: Line): void => void process.stdout.write(`${JSON.stringify(line)}\n`);

const [role, keyB64, tokenB64] = process.argv.slice(2);
const writeToken = new Uint8Array(Buffer.from(tokenB64!, "base64"));
const key = await importRoomKey(new Uint8Array(Buffer.from(keyB64!, "base64")));

const ws = {
  binaryType: "",
  readyState: 0,
  onopen: null as null | (() => void),
  onmessage: null as null | ((ev: { data: unknown }) => void),
  onerror: null as null | (() => void),
  onclose: null as null | ((ev: { code: number; reason: string }) => void),
  send(data: Uint8Array | string): void {
    say(typeof data === "string" ? { s: data } : { b: Buffer.from(data).toString("base64") });
  },
  close(): void {
    ws.readyState = 3;
    say({ closed: true });
  },
};
let dialed = false;
const dial = (): typeof ws => {
  if (dialed) {
    ws.readyState = 0;
    // After the client has set its handlers.
    setTimeout(() => say({ ev: "dial" }), 0);
  }
  dialed = true;
  return ws;
};
const socket = new CollabSocket({ wsUrl: "ws://interop/r/room", role: role as "host" | "guest", key, wsFactory: dial, keepaliveMs: 0, maxConnectionMs: 0 });

let command: (line: Line) => void;
if (role === "host") {
  const host = new CollabHost(socket, {
    header: { sessionId: "ts-session", title: "from TypeScript", model: "model-a", hostName: "tess", startedAt: 1000 },
    writeToken,
    allowGuestWrite: true,
    posture: () => ({ cui: false, lockdown: true }),
    onGuestPrompt: (text, guest) => say({ ev: "prompt", text, from: guest.name }),
    onGuestInterject: (target, text) => say({ ev: "interject", target, text }),
  });
  host.start();
  command = (line) => {
    if (line.cmd === "userTurn") host.pushUserTurn(String(line.text));
    if (line.cmd === "event") host.pushEvent(line.event as never);
    if (line.cmd === "stop") host.stop(String(line.reason));
  };
} else {
  const guest = new CollabGuest(socket, { name: "tess", writeToken }, {
    onWelcome: (w) => say({ ev: "welcome", header: w.header, transcript: w.transcript, readOnly: w.readOnly, posture: w.posture }),
    onEvent: (event, seq) => say({ ev: "event", event, seq }),
    onUserTurn: (text, from, seq) => say({ ev: "userTurn", text, from, seq }),
    onEnd: (reason) => say({ ev: "end", reason }),
  });
  guest.start();
  command = (line) => {
    if (line.cmd === "prompt") guest.sendPrompt(String(line.text));
    if (line.cmd === "interject") guest.interject("master", String(line.text));
  };
}

socket.connect();

const reader = Bun.stdin.stream().getReader();
const decoder = new TextDecoder();
let buffered = "";
for (;;) {
  const { value, done } = await reader.read();
  if (done) break;
  buffered += decoder.decode(value, { stream: true });
  let end: number;
  while ((end = buffered.indexOf("\n")) >= 0) {
    const line = JSON.parse(buffered.slice(0, end)) as Line;
    buffered = buffered.slice(end + 1);
    if (typeof line.cut === "number") {
      ws.readyState = 3;
      ws.onclose?.({ code: line.cut, reason: "" });
    } else if (line.open) {
      ws.readyState = 1;
      ws.onopen?.();
    } else if (typeof line.b === "string") {
      const bytes = Buffer.from(line.b, "base64");
      ws.onmessage?.({ data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) });
    } else if (typeof line.s === "string") {
      ws.onmessage?.({ data: line.s });
    } else {
      command(line);
    }
  }
}
process.exit(0);
