// Differential cases for desktop/process_view.ts. The TS source is a module-level `let`, so each case
// registers its own source before reading (the "none" case runs first, before any registration).
// Sources that return a non-array are TS-only (see diffskip): the Rust type system rules them out.
import { type ProcessView, browserProcesses, setBrowserProcessSource } from "../../../../../desktop/process_view.ts";

type Scenario = { source: "none" } | { source: "throws" } | { source: "items"; items: ProcessView[] };

const v = (id: string, kind: ProcessView["kind"], over: Partial<ProcessView> = {}): ProcessView => ({
  id, kind, label: `label ${id}`, status: "running", startedAt: 1_700_000_000_000, lastActivityAt: null, detail: "", ...over,
});

const scenarios: Scenario[] = [
  { source: "none" },
  { source: "items", items: [] },
  { source: "items", items: [v("b1", "browser")] },
  { source: "items", items: [v("b1", "browser"), v("b2", "browser"), v("b3", "browser")] },
  { source: "throws" },
  { source: "items", items: [v("m", "master-turn"), v("l", "lane"), v("i", "import")] },
  { source: "items", items: [v("n", "browser", { startedAt: null, lastActivityAt: null })] },
  { source: "items", items: [v("z", "browser", { startedAt: 0, lastActivityAt: 0.5 })] },
  { source: "items", items: [v("s\u00e9ssion/\u65e5\u672c", "lane", { label: "", detail: "C:\\path\\to\nline two" })] },
  { source: "throws" },
  { source: "items", items: [v("x", "import", { status: "\u2713 done", detail: "/usr/local/bin" })] },
  { source: "items", items: [v("dup", "browser"), v("dup", "browser")] },
];

export function cases(): unknown {
  // Back to "no source registered" so the first scenario is real even if cases() runs twice.
  setBrowserProcessSource(null as unknown as () => ProcessView[]);
  return scenarios.map((s) => {
    if (s.source === "throws") setBrowserProcessSource(() => { throw new Error("boom"); });
    else if (s.source === "items") setBrowserProcessSource(() => s.items);
    return { fn: "browserProcesses", input: s, output: browserProcesses() };
  });
}
