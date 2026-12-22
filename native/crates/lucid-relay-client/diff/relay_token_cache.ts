// Differential cases for relay_token_cache: imports the original TS and records inputs plus outputs.
// Each case is a script over one cache with an injected clock. Ops: ["clock", t] sets the clock,
// ["set", token, expiresAt], ["clear"], ["get"] and ["present"] record their result in `output` (in order).
import { RelayTokenCache } from "../../../../desktop/collab/relay_token_cache.ts";

type Op = ["clock", number] | ["set", string, number] | ["clear"] | ["get"] | ["present"];

function run(start: number, skewMs: number | null, ops: Op[]): unknown {
  let clock = start;
  const c = new RelayTokenCache({ now: () => clock, ...(skewMs === null ? {} : { skewMs }) });
  const output: unknown[] = [];
  for (const op of ops) {
    if (op[0] === "clock") clock = op[1];
    else if (op[0] === "set") c.set(op[1], op[2]);
    else if (op[0] === "clear") c.clear();
    else if (op[0] === "get") output.push(c.get());
    else output.push(c.present);
  }
  return { fn: "script", input: { start, skewMs, ops }, output };
}

export async function cases(): Promise<unknown[]> {
  const N = 1_800_000_000_000;
  return [
    run(N, 60_000, [["set", "tok", N + 3600_000], ["get"], ["present"]]),
    run(N, 60_000, [["set", "tok", N + 90_000], ["get"], ["clock", N + 40_000], ["get"], ["present"]]),
    run(N, null, [["get"], ["present"], ["set", "tok", N + 3600_000], ["clear"], ["get"], ["present"]]),
    run(N, null, [["set", "", N + 3600_000], ["get"], ["set", "tok", N - 1], ["get"], ["set", "tok", N], ["get"]]),
    run(N, null, [["set", "old", N + 120_000], ["set", "new", N + 3600_000], ["get"]]),
    run(N, null, [["set", "a", N + 3600_000], ["set", "", N + 3600_000], ["get"], ["present"]]),
    run(N, null, [["set", "a", N + 3600_000], ["set", "b", N - 5], ["get"]]),
    run(N, null, [["set", "edge", N + 60_000], ["get"], ["set", "edge2", N + 60_001], ["get"], ["clock", N + 1], ["get"]]),
    run(N, 0, [["set", "zero", N + 1], ["get"], ["clock", N + 1], ["get"], ["present"]]),
    run(N, -1000, [["set", "neg", N + 1], ["clock", N + 500], ["get"], ["clock", N + 1001], ["get"]]),
    run(0, null, [["set", "caf\u00e9 \u{1F600}", 61_000], ["get"], ["clock", 1000], ["get"]]),
    run(N, null, [["set", "t", N + 3600_000], ["clock", N + 3600_000 + 1], ["get"], ["clock", N], ["get"], ["present"]]),
    run(N, 120_000, [["set", "t", N + 100_000], ["get"], ["present"], ["clear"], ["clear"], ["present"]]),
  ];
}
