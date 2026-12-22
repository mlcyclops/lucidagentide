// Differential cases for fleet_status: imports the original TS and records inputs plus outputs.
import { LANE_ATTENTION, LANE_STATUS_ORDER, LANE_STATUS_WORDS, displayStatus, laneRollup, newlyStuck } from "../../../../desktop/collab/fleet_status.ts";

// Object.prototype keys ("constructor", "toString", "__proto__") are left out of every status list: the TS
// record lookups return inherited values there (a TS bug, see MAPPING_fleet_status.md).
const STATUSES = [...LANE_STATUS_ORDER, "", "hibernating", "Working", "\u00e9tat", "needs approval", "done "];

type In = { status: string; stuck?: boolean; livenessState?: string };
const toTs = (l: In & { id?: string; name?: string }) => ({
  ...l,
  progress: l.livenessState === undefined ? undefined : { liveness: { state: l.livenessState } },
});

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [{ fn: "LANE_STATUS_ORDER", input: null, output: LANE_STATUS_ORDER }];
  for (const s of STATUSES) {
    out.push({ fn: "laneStatusWord", input: s, output: LANE_STATUS_WORDS[s] ?? null });
    out.push({ fn: "laneIsAttention", input: s, output: LANE_ATTENTION[s] === true });
  }
  for (const status of ["working", "awaiting-input", "error", "done", "likely-stuck", "", "WORKING"]) {
    for (const stuck of [undefined, false, true]) {
      for (const livenessState of [undefined, "stuck", "working", "STUCK", ""]) {
        const l: In = { status };
        if (stuck !== undefined) l.stuck = stuck;
        if (livenessState !== undefined) l.livenessState = livenessState;
        out.push({ fn: "displayStatus", input: l, output: displayStatus(toTs(l)) });
      }
    }
  }
  const lane = (id: string, status: string, livenessState?: string) => ({ id, status, ...(livenessState === undefined ? {} : { livenessState }) });
  const stuckSets: { before: string[]; lanes: ReturnType<typeof lane>[] }[] = [
    { before: [], lanes: [] },
    { before: ["a"], lanes: [] },
    { before: [], lanes: [lane("a", "working", "stuck"), lane("b", "working", "working")] },
    { before: ["a"], lanes: [lane("a", "working", "stuck")] },
    { before: ["a"], lanes: [lane("a", "working", "working")] },
    { before: [], lanes: [lane("z", "working", "stuck"), lane("a", "working", "stuck"), lane("m", "working", "stuck")] },
    { before: ["m"], lanes: [lane("z", "working", "stuck"), lane("a", "working", "stuck"), lane("m", "working", "stuck")] },
    { before: [], lanes: [lane("a", "error", "stuck"), lane("b", "done", "stuck"), lane("c", "working")] },
    { before: [], lanes: [lane("a", "working", "stuck"), lane("a", "working", "stuck")] },
    { before: [], lanes: [lane("", "working", "stuck"), lane("\u00fc/\\", "working", "stuck")] },
    { before: ["x", "y"], lanes: [lane("y", "working", "stuck"), lane("x", "working")] },
  ];
  for (const c of stuckSets) {
    const r = newlyStuck(new Set(c.before), c.lanes.map(toTs));
    out.push({ fn: "newlyStuck", input: c, output: { now: [...r.now].sort(), fresh: r.fresh.map((l) => ({ id: l.id, status: l.status, livenessState: l.livenessState ?? null })) } });
  }
  const r = (status: string, name?: string, id?: string) => ({ status, ...(name === undefined ? {} : { name }), ...(id === undefined ? {} : { id }) });
  const rollups = [
    [],
    [r("stopped", "e"), r("done", "d"), r("working", "c"), r("awaiting-input", "b"), r("needs-approval", "a")],
    [r("working", "api"), r("done", "docs"), r("working", "web")],
    [r("done", "a"), r("stopped", "b"), r("needs-approval", "c")],
    [r("hibernating", "z"), r("working", "a")],
    [r("working", undefined, "lane-7")],
    [r("working")],
    [r("working", "", "")],
    [r("working", "", "id-1")],
    [r("zeta", "1"), r("alpha", "2"), r("zeta", "3"), r("", "4"), r("likely-stuck", "5")],
    [r("starting", "\u00fcml\u00e4ut"), r("error", "a, b"), r("error", "c:d")],
    ...LANE_STATUS_ORDER.map((s) => [r(s, "x")]),
  ];
  for (const lanes of rollups) out.push({ fn: "laneRollup", input: lanes, output: laneRollup(lanes) });
  return out;
}
