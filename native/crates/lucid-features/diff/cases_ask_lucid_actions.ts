// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/ask_lucid_actions.ts.
// - split_actions: in = reply; fuzzed lines around the fence regex, which Rust rewrites by hand.
// - parse_actions: in = { reply, known }; out = { text, actions, dropped }, each action with its details and scanned text.
// - settings_context: in = the posted object. known_from: in = { status, snapshot, withheld }.
// - constants: the brief, labels and limits.
import {
  ACTION_LIMITS, ASK_ACTION_KINDS, ASK_ACTIONS_BRIEF, ASK_KIND_LABEL, ASK_RISK_LABEL, ASK_SETTING_KEYS, ASK_SETTINGS, ASK_VIEWS,
  actionDetails, actionText, knownFrom, parseActions, settingsContext, splitActions, type KnownIds,
} from "../../../../desktop/ask_lucid_actions.ts";
import { prng } from "./prng.ts";

const LINES = [
  "```lucid-actions", "~~~lucid-actions", "````lucid-actions", "```", "~~~", "````", "``", " \t```", "```  ", "```json",
  " ``` lucid-actions \t", "```lucid-actions x", "```lucid-next", "[]", "[1,", "text", "", " ", "\u00a0", "a\r", "```\r", "```lucid-actions\r",
  "```~lucid-actions", "say ```", "``````lucid-actions", "``````",
];

function fuzz(): string[] {
  const r = prng(7);
  return Array.from({ length: 600 }, () => r.many(LINES, 12).join("\n"));
}

const KNOWN: KnownIds = { laneIds: ["lane-1", "lane-2"], taskIds: ["t-1", "t-2"], hasGoal: true, images: 2 };

const SCALARS: unknown[] = [
  null, true, false, 0, 1, 2, 3, 1.5, -1, 8, 1e21, "", " ", "x", "docs", "lane-1", "lane-2", "lane-9", "t-1", "t-404", "fleet", "local-models",
  "season.follow", "theme", "toolOutput.window", "on", "OFF", " Always ", "auto", "32", "lucid-dark", "a b", "İ", "K", "$", "$ make test",
  "one\ntwo\r\nthree\tfour", "a\u0007\u0000b\u2028c\u2029d\u007fe\u0085f\ufeffg\u00a0h", "\u000b\u000c", "🦀".repeat(20), "🦀".repeat(21), "n".repeat(40), "n".repeat(41),
  "w".repeat(240), "w".repeat(241), "c".repeat(300), "c".repeat(301), "i".repeat(2000), "i".repeat(2001), [], {}, ["t-1"], ["t-1", "t-1", "t-2"], ["ok", "$ x"], ["ok", ""], ["a\nb"],
  Array.from({ length: 10 }, (_, i) => `c${i}`), Array.from({ length: 11 }, (_, i) => `c${i}`),
];
const KINDS = [...ASK_ACTION_KINDS, "run_shell", "", "Spawn_lane"];
const KEYS = ["name", "prompt", "laneId", "text", "title", "outputContract", "checks", "assignee", "dependsOn", "view", "key", "value", "image", "instruction", "extra"];
// A valid params object per kind, so mutations of it reach the deep branches.
const GOOD: Record<string, Record<string, unknown>> = {
  spawn_lane: { name: "docs", prompt: "Write\nit." },
  prompt_lane: { laneId: "lane-1", text: "go" },
  add_orbit_task: { title: "T", prompt: "P", outputContract: "C", checks: ["ok", "$ make test"], assignee: "lane-2", dependsOn: ["t-1"] },
  open_view: { view: "orbit" },
  set_setting: { key: "season.follow", value: "on" },
  edit_image: { image: 1, instruction: "Bluer." },
};

function actions(): unknown[] {
  const r = prng(11);
  return Array.from({ length: 900 }, () => {
    const kind = r.pick(KINDS);
    const params: Record<string, unknown> = { ...(GOOD[kind] ?? { name: "n" }) };
    for (let i = r.below(3); i > 0; i--) {
      const key = r.pick(Object.keys(params).concat(r.pick(KEYS)));
      if (r.below(5) === 0) delete params[key]; else params[key] = r.pick(SCALARS);
    }
    const raw: Record<string, unknown> = { kind, params };
    if (r.below(2)) raw.label = r.pick(SCALARS);
    if (r.below(2)) raw.why = r.pick(SCALARS);
    return raw;
  });
}

function replies(): { reply: string; known: KnownIds }[] {
  const r = prng(13);
  const all = actions();
  const out: { reply: string; known: KnownIds }[] = all.map((a) => ({ reply: "```lucid-actions\n" + JSON.stringify([a]) + "\n```", known: KNOWN }));
  for (let i = 0; i < 100; i++) {
    const list = r.many(all, 6);
    const known: KnownIds = { laneIds: r.many(KNOWN.laneIds, 3), taskIds: r.many(KNOWN.taskIds, 3), hasGoal: r.below(3) > 0, images: r.below(3) };
    out.push({ reply: `before\n\n\n\n\`\`\`lucid-actions\n${JSON.stringify(list, null, 2)}\n\`\`\`\n\nafter `, known });
  }
  for (const body of ["{}", "3", "\"x\"", "null", "not json", "[1,]", "[null, 4, \"a\", []]", "\ufeff[]", " [] "]) {
    out.push({ reply: "```lucid-actions\n" + body + "\n```", known: KNOWN });
  }
  return out;
}

const SETTINGS: unknown[] = [
  null, "x", [], {}, { "season.follow": "off", "mini.presence": "sometimes", theme: "lucid-dark", "toolOutput.window": "omp", evil: "no" },
  { "season.follow": true, "season.theme": false, theme: 5, "mini.presence": "Always", "suggest.enabled": " TRUE ", "sessions.autoArchive": 0, "toolOutput.window": 8.0 },
  { theme: -1, "season.theme": 1e21, "toolOutput.window": "16" }, { theme: "K-1", "season.theme": "a".repeat(41) }, { theme: "a".repeat(40), "season.theme": "-a" },
];

const KNOWN_FROM: { status: unknown; snapshot: unknown; withheld: { fleet: boolean; orbit: boolean } }[] = [];
for (const status of [null, {}, { lanes: "x" }, { lanes: [{ id: "a" }, { id: "" }, { id: 3 }, null, "a", { id: "b" }] }]) {
  for (const snapshot of [null, {}, { goal: null }, { goal: [] }, { goal: "x" }, { goal: {} }, { goal: { status: "done", tasks: [{ id: "t" }] } }, { goal: { status: "active", tasks: [{ id: "t" }, {}] } }, { goal: { status: 4, tasks: "x" } }]) {
    for (const withheld of [{ fleet: false, orbit: false }, { fleet: true, orbit: true }]) KNOWN_FROM.push({ status, snapshot, withheld });
  }
}

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    split_actions: fuzz().map((s) => ({ in: s, out: splitActions(s) })),
    parse_actions: replies().map((c) => {
      const p = parseActions(c.reply, c.known);
      return { in: c, out: { ...p, shown: p.actions.map((a) => ({ text: actionText(a), rows: actionDetails(a) })) } };
    }),
    settings_context: SETTINGS.map((s) => ({ in: s, out: settingsContext(s) })),
    known_from: KNOWN_FROM.map((c) => ({ in: c, out: knownFrom(c.status, c.snapshot, c.withheld) })),
    constants: [{ in: null, out: {
      brief: ASK_ACTIONS_BRIEF,
      limits: ACTION_LIMITS,
      kinds: ASK_ACTION_KINDS.map((k) => [k, ASK_KIND_LABEL[k]]),
      risks: ASK_RISK_LABEL,
      views: ASK_VIEWS,
      settings: ASK_SETTING_KEYS.map((k) => [k, ASK_SETTINGS[k].label, ASK_SETTINGS[k].values]),
    } }],
  };
}
