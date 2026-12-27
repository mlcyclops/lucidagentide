// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for crypto and frames: envelopes and seals made by the original, and its frame predicates.
import { importRoomKey, packEnvelope, seal } from "../../../../desktop/collab/crypto.ts";
import { isGuestFrame, isHostFrame, isSignalFrame, validPromptAudio, validSttSource } from "../../../../desktop/collab/frames.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const b64 = (b: Uint8Array) => Buffer.from(b).toString("base64");
  for (const peer of [0, 1, 7, 255, 256, 65536, 0xdeadbeef, 0xffffffff]) {
    out.push({ fn: "envelope", peer, sealed: b64(new Uint8Array([peer & 255, 2, 3])), wire: b64(packEnvelope(peer, new Uint8Array([peer & 255, 2, 3]))) });
  }
  // A seeded IV keeps the fixture stable across regenerations.
  const real = crypto.getRandomValues.bind(crypto);
  let seed = 99;
  crypto.getRandomValues = (<T extends ArrayBufferView>(array: T): T => {
    const bytes = new Uint8Array(array.buffer, array.byteOffset, array.byteLength);
    for (let i = 0; i < bytes.length; i++) { seed = (seed * 48271) % 2147483647; bytes[i] = seed & 255; }
    return array;
  }) as typeof crypto.getRandomValues;
  try {
    const raw = new Uint8Array(32).map((_, i) => i * 7);
    const key = await importRoomKey(raw);
    const turn = { role: "assistant", text: "t", seq: 2, thinking: "h", tools: [{ name: "edit", detail: "a", code: { path: "a", patch: "p" }, ok: false, elapsedMs: 1.5, add: 1, del: 0 }], blocks: [{ reason: "r", severity: "s" }], error: "e", live: true };
    const header = { sessionId: "s", title: "t", model: "m", hostName: "h", startedAt: 1_700_000_000_000 };
    const people = [{ peerId: 1, name: "bob", role: "guest", access: "edit" }];
    const posture = { cui: false, lockdown: true };
    const options = { models: [{ value: "v", name: "n" }], activeModel: "v", workspaces: [{ id: "i", name: "w", isGit: true }], activeWorkspaceId: null };
    const frames: any[] = [
      { t: "welcome", protocol: 1, header, transcript: [turn], participants: people, readOnly: false, posture, since: 1, complete: false },
      { t: "event", event: { type: "usage", used: 1, size: 3, cost: 0.000001 }, lane: "l", seq: 4 },
      { t: "state", participants: people, model: "m", contextPct: null, posture },
      { t: "options", options },
      { t: "user-turn", text: "é 🦀 \u2028", from: "a", seq: 1 },
      { t: "user-turn", text: "lone \ud800 half", from: "a" },
      { t: "bye", reason: "r" },
      { t: "error", message: "m" },
      { t: "lane-sync", lane: "l", transcript: [{ role: "user", text: "u" }] },
      { t: "hello", protocol: 1, name: "n", writeToken: "tok", since: 3 },
      { t: "prompt", text: "p", images: ["data:image/png;base64,QQ=="], audio: { b64: "QUJD", mime: "audio/wav" }, sttSource: "device-local" },
      { t: "abort" },
      { t: "set-model", value: "v" },
      { t: "set-workspace", id: "i" },
      { t: "fleet-prompt", laneId: "l", text: "x" },
      { t: "fleet-stop", laneId: "l" },
      { t: "fleet-answer", laneId: "l", askId: "a", allow: true, scope: "once" },
      { t: "interject", target: "master", text: "x" },
      { t: "watch", target: "l" },
      { t: "signal", signal: { t: "sdp", sdp: { type: "offer", sdp: "v=0" } } },
      { t: "signal", signal: { t: "ice", candidate: { candidate: "c", sdpMid: "0", sdpMLineIndex: 0, usernameFragment: "u" } } },
      { t: "signal", signal: { t: "bye" } },
    ];
    for (const frame of frames) {
      out.push({
        fn: "seal", key: b64(raw), sealed: b64(await seal(key, frame)), json: JSON.stringify(frame),
        side: isSignalFrame(frame) ? "signal" : isGuestFrame(frame) ? "guest" : isHostFrame(frame) ? "host" : "none",
      });
    }
  } finally {
    crypto.getRandomValues = real as typeof crypto.getRandomValues;
  }
  for (const mime of ["audio/wav", "audio/WAV", "audio/x-wav", "audio/wave", "audio/webm;codecs=opus", "audio/m4a", "audio/mpeg;", "audio/aac", "audio/wavx", "audio/", "video/mp4", " audio/ogg", "audio/ogg\n", "audio/mp4 ;x"]) {
    for (const data of ["QUJD", "", "a b", "QUJD\n", "-_", "=", "/+9="]) {
      out.push({ fn: "audio", audio: { b64: data, mime }, ok: validPromptAudio({ b64: data, mime }) });
    }
  }
  for (const s of ["device-local", "device-cloud", "host", "Host", "", "device"]) out.push({ fn: "stt", s, ok: validSttSource(s) });
  return out;
}
