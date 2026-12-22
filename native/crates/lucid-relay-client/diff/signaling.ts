// Differential cases for signaling: imports the original TS and records inputs plus outputs.
// isSdp/isIce over single messages; LoopbackSignaling and RelaySignaling as op scripts whose event log
// (deliveries, sends, peer reads) must match. "pump" in a loopback script is `await tick()` (TS) / `pump()`
// (Rust); the TS side logs ["pumped", n] with n = deliveries since the previous pump.
// ICE optional fields are either absent or non-null so the JSON round trip is exact (Rust Option has no
// separate "null" state).
import { isIce, isSdp, LoopbackSignaling, RelaySignaling, type SignalMessage } from "../../../../desktop/collab/signaling.ts";

const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));
const offer: SignalMessage = { t: "sdp", sdp: { type: "offer", sdp: "v=0..." } };
const answer: SignalMessage = { t: "sdp", sdp: { type: "answer", sdp: "a" } };
const ice: SignalMessage = { t: "ice", candidate: { candidate: "candidate:1 ...", sdpMid: "0", sdpMLineIndex: 0 } };
const iceFull: SignalMessage = { t: "ice", candidate: { candidate: "c\u00e9 \u{1F600}", sdpMid: "audio", sdpMLineIndex: 3, usernameFragment: "uf/rag" } };
const iceBare: SignalMessage = { t: "ice", candidate: { candidate: "" } };
const bye: SignalMessage = { t: "bye" };
const odd: SignalMessage = { t: "sdp", sdp: { type: "", sdp: "" } };

type LOp = ["on", "a" | "b", string] | ["send", "a" | "b", SignalMessage] | ["close", "a" | "b"] | ["pump"];
type ROp = ["on", string] | ["send", SignalMessage] | ["deliver", SignalMessage] | ["close"] | ["peer"];

async function loop(ops: LOp[]): Promise<unknown> {
  const hub = new LoopbackSignaling();
  const ep = { a: hub.endpoint("a"), b: hub.endpoint("b") };
  const log: unknown[] = [];
  let since = 0;
  for (const op of ops) {
    if (op[0] === "on") { const tag = op[2]; ep[op[1]].onMessage((m) => { since++; log.push(["recv", tag, m]); }); }
    else if (op[0] === "send") ep[op[1]].send(op[2]);
    else if (op[0] === "close") ep[op[1]].close();
    else { await tick(); log.push(["pumped", since]); since = 0; }
  }
  return { fn: "loopback", input: ops, output: log };
}

function relay(target: number, ops: ROp[]): unknown {
  const log: unknown[] = [];
  const s = new RelaySignaling((m, t) => log.push(["sent", m, t]), target);
  for (const op of ops) {
    if (op[0] === "on") { const tag = op[1]; s.onMessage((m) => log.push(["recv", tag, m])); }
    else if (op[0] === "send") s.send(op[1]);
    else if (op[0] === "deliver") s.deliver(op[1]);
    else if (op[0] === "close") s.close();
    else log.push(["peer", s.peer]);
  }
  return { fn: "relay", input: { target, ops }, output: log };
}

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const m of [offer, answer, ice, iceFull, iceBare, bye, odd, { t: "sdp", sdp: { type: "pranswer", sdp: "x\r\ny" } }, { t: "ice", candidate: { candidate: "x", sdpMLineIndex: -1 } }, { t: "ice", candidate: { candidate: "x", usernameFragment: "" } }] as SignalMessage[]) {
    out.push({ fn: "isSdp", input: m, output: isSdp(m) });
    out.push({ fn: "isIce", input: m, output: isIce(m) });
  }
  out.push(await loop([["on", "a", "A"], ["on", "b", "B"], ["send", "a", offer], ["send", "b", answer], ["send", "b", iceBare], ["pump"]]));
  out.push(await loop([["on", "b", "B"], ["close", "a"], ["send", "a", bye], ["pump"]]));
  out.push(await loop([["on", "b", "B"], ["send", "a", bye], ["close", "b"], ["pump"]]));
  out.push(await loop([["send", "a", offer], ["on", "b", "B"], ["pump"], ["send", "a", answer], ["pump"]]));
  out.push(await loop([["on", "b", "B1"], ["send", "a", offer], ["on", "b", "B2"], ["send", "a", answer], ["pump"]]));
  out.push(await loop([["on", "a", "A"], ["send", "a", offer], ["pump"]]));
  out.push(await loop([["pump"], ["on", "a", "A"], ["on", "b", "B"], ["send", "a", iceFull], ["send", "a", ice], ["send", "b", bye], ["pump"], ["pump"]]));
  out.push(await loop([["on", "a", "A"], ["on", "b", "B"], ["close", "b"], ["send", "b", offer], ["send", "a", offer], ["pump"]]));
  out.push(await loop([["on", "a", "A"], ["on", "b", "B"], ["send", "a", odd], ["pump"], ["close", "a"], ["send", "b", bye], ["pump"]]));
  out.push(await loop([["on", "a", "A"], ["on", "b", "B"], ...Array.from({ length: 5 }, (_, i) => ["send", i % 2 ? "a" : "b", { t: "ice", candidate: { candidate: `c${i}` } }] as LOp), ["pump"]]));
  out.push(relay(7, [["on", "H"], ["send", offer], ["deliver", answer], ["send", ice], ["peer"]]));
  out.push(relay(0, [["on", "G"], ["close"], ["send", bye], ["deliver", bye], ["peer"]]));
  out.push(relay(0, [["send", bye], ["deliver", bye]]));
  out.push(relay(4294967295, [["peer"], ["send", iceFull]]));
  out.push(relay(3, [["on", "X"], ["on", "Y"], ["deliver", offer]]));
  out.push(relay(3, [["on", "X"], ["close"], ["on", "Y"], ["deliver", offer], ["send", offer]]));
  out.push(relay(1, [["deliver", offer], ["on", "X"], ["deliver", odd], ["deliver", iceBare]]));
  out.push(relay(2, [["close"], ["close"], ["peer"]]));
  out.push(relay(9, [["on", "X"], ["send", answer], ["send", ice], ["deliver", bye], ["send", bye], ["close"], ["send", bye]]));
  out.push(relay(5, [["peer"]]));
  return out;
}
