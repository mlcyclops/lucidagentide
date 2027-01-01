// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of the comparison in src/voice/on_demand.rs: runs the WhisperOnDemand of desktop/lean_start.ts on
// the scripts of events read from standard input and writes the calls each one made. The clock and the timers are its
// own, so a script of many minutes takes no time and every call has an exact one.

import { WhisperOnDemand } from "../../../../desktop/lean_start.ts";

type Op =
  | { op: "clip"; takes: number }
  | { op: "switched" | "wanted" | "foreign"; on: boolean }
  | { op: "nextStart"; takes: number | null; comes_up: boolean }
  | { op: "die" };
interface Script { idle: number; wait: number; events: (Op & { at: number })[] }

interface Timer { at: number; nth: number; fire(): void }
const timers = new Set<Timer>();
let now = 0;
let made = 0;
globalThis.setTimeout = ((fire: () => void, ms = 0) => { const t = { at: now + ms, nth: made++, fire }; timers.add(t); return t; }) as unknown as typeof setTimeout;
globalThis.clearTimeout = ((t: Timer) => { timers.delete(t); }) as unknown as typeof clearTimeout;
performance.now = () => now;

function sleep(ms: number): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
}

/** Fires the timers up to `at`, in order. */
async function advance(at: number): Promise<void> {
  for (;;) {
    // setImmediate is the real one: every promise that can go on has gone on after it.
    const { promise, resolve } = Promise.withResolvers<void>();
    setImmediate(resolve);
    await promise;
    let next: Timer | undefined;
    for (const t of timers) if (!next || t.at < next.at || (t.at === next.at && t.nth < next.nth)) next = t;
    if (!next || next.at > at) break;
    timers.delete(next);
    now = next.at;
    next.fire();
  }
  now = at;
}

async function run(script: Script, after: number): Promise<[number, string][]> {
  timers.clear();
  now = 0;
  const calls: [number, string][] = [];
  const call = (what: string): void => { calls.push([now, what]); };
  // The server and the settings, stood in for, as in on_demand.rs.
  const w = { wanted: true, foreign: false, takes: 20 as number | null, comesUp: true, spawned: false, up: false, ended: 0 };
  function end(): void {
    w.spawned = false;
    w.up = false;
    w.ended++;
  }
  const whisper = new WhisperOnDemand({
    idleMs: script.idle,
    startWaitMs: script.wait,
    wanted: () => { call("wanted"); return w.wanted; },
    answers: async () => { call("healthy"); return w.up || w.foreign; },
    start: async () => {
      call("start");
      w.spawned = true;
      const { takes, comesUp, ended } = w;
      if (takes === null) await Promise.withResolvers<never>().promise;
      else await sleep(takes);
      if (w.ended === ended) { w.up = comesUp; w.spawned = comesUp; }
    },
    owned: () => { call("owned"); return w.spawned; },
    stop: () => { call("stop"); end(); },
  });
  let clips = 0;
  for (const e of script.events) {
    await advance(e.at);
    switch (e.op) {
      case "clip": {
        const n = ++clips;
        void whisper.use(async () => {
          call(`clip ${n} begins, up ${w.up}`);
          if (e.takes > 0) await sleep(e.takes);
          call(`clip ${n} ends`);
        });
        break;
      }
      case "switched": whisper.switched(e.on); break;
      case "wanted": w.wanted = e.on; break;
      case "foreign": w.foreign = e.on; break;
      case "nextStart": w.takes = e.takes; w.comesUp = e.comes_up; break;
      case "die": end(); break;
    }
  }
  await advance(now + after);
  return calls;
}

const { after, scripts } = (await Bun.stdin.json()) as { after: number; scripts: Script[] };
const logs: [number, string][][] = [];
for (const script of scripts) logs.push(await run(script, after));
process.stdout.write(JSON.stringify(logs), () => process.exit(0));
