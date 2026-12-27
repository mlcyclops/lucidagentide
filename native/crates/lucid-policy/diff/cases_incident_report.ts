// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/incident_report.ts. All pure; the injected `rand` is a constant `r`.

import { buildIncident, incidentId, isIncidentKind, isIncidentOutcome, issueUrl, redact, stripDiagnostics, type IncidentInput } from "../../../../desktop/incident_report.ts";

type Case = { input: unknown; output: unknown };
const T0 = 1_790_000_000_000;
const HOME = "C:\\Users\\alice";

const TEXTS: string[] = [
  "",
  "plain text, nothing secret",
  "Authorization: Bearer abcdefghijklmnop",
  "bearer short",
  "x-api-key: 'ABCDEFGH12345678'",
  "password= token=\"abcdefghijkl\"",
  "secret=token: abcdefghijkl",
  "password=secret: Tr0ub4dor3xyz",
  "key sk-ant-api03-SECRETSECRET and sk-short",
  "ghp_ABCDEFGHIJKLMNOPQRSTUV gho_abcdefghijklmn ghx_ABCDEFGHIJKLMN",
  "xoxb-1234567890-abc AIzaSyA1234567890abcdefghijk",
  "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig_nat-ure",
  '{"refresh_token":"r1r2r3r4r5r6r7r8","password": "hunter2hunter2", "token":"short"}',
  "client-secret=abcdefgh12345678; apikey: 'zzzzzzzzzz'",
  "author enrique@example.com and ünïcode@exämple.com",
  `nonce ${"a".repeat(64)} short ${"b".repeat(39)} ${"F".repeat(40)}`,
  `${HOME}\\.omp\\logs`,
  "C:/Users/alice/.omp and c:\\users\\ALICE\\x",
  "C:\\\\Users\\\\alice\\\\.omp",
  "C:\\Users\\bob\\.omp\\logs and C:/Users/bob/x and /home/carol/.omp and /Users/dave/a",
  "D:\\Users\\eve\\x /home/ /Users/\"q\"",
  "日本語 テキスト 🙂 with Bearer 日本語日本語日本語日本",
  "multi\nline\r\nwith\ttabs",
  "regex chars $1 $& \\1 (a|b)* [x]",
];

const HOMES: (string | null)[] = [null, HOME, "", "C:\\", "/home/alice", "C:\\Users\\a.b+c(d)", "/Users/zoë"];

const DIAG = [
  "",
  "engine up",
  "engine up\n[ASKSAGE_DIAG] {\"raw\":\"x\"}\nagent exited",
  'x","anomaly":"truncated","raw" : "{}"}\nkept',
  "a\n\nb\n",
  "[asksage_diag] lower case kept",
  '"raw":\n"rawx": kept',
  "line\r\n[ASKSAGE_DIAG]\r\nnext\r\n",
  "ünï\n\"raw\":🙂\nend",
  "\n\n\n",
];

const base = (over: Partial<IncidentInput> = {}): IncidentInput => ({
  kind: "unclean-shutdown",
  outcome: "pending",
  product: "LucidAgent",
  version: "2.3.0-beta.8",
  platform: "win32",
  arch: "x64",
  summary: `The previous run exited without a clean shutdown. Workspace ${HOME}\\repo.`,
  events: [{ at: T0, what: "Found engine 4242 from the previous run" }],
  home: HOME,
  ...over,
});

const nul = (v: unknown): unknown => JSON.parse(JSON.stringify(v ?? null));

export default function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};
  out.stripDiagnostics = DIAG.map((text) => ({ input: { text }, output: stripDiagnostics(text) }));
  out.redact = [];
  for (const text of TEXTS) for (const home of [null, HOME]) out.redact.push({ input: { text, home }, output: redact(text, home ?? undefined) });
  for (const home of HOMES) {
    const text = `${home ?? ""}\\x ${(home ?? "").replace(/\\/g, "/")}/y ${(home ?? "").toUpperCase()}\\z`;
    out.redact.push({ input: { text, home }, output: redact(text, home ?? undefined) });
  }

  // JS regex without the u flag counts {8,} in UTF-16 units: an astral char is 2 units
  for (const text of ["password=🔑🔑🔑🔑", "password=🔑🔑🔑", "token=𝒜𝒜𝒜𝒜 tail", "secret: \"😀😀😀😀\"", "api_key=éééééééé", "api_key=ééééééé", "passwd=a😀😀😀", "authorization=😀😀😀x", "client_secret=🔑abc🔑", "password=🔑🔑🔑🔑🔑🔑🔑🔑"]) {
    out.redact.push({ input: { text, home: null }, output: redact(text) });
  }

  out.incidentId = [
    [T0, 0], [T0, 0.5], [T0, 0.999999], [0, 0.1], [-5, 0.1], [1, 0], [1_700_000_000_123, 0.25], [253_402_300_799_999, 0.75], [T0 + 999, 1 / 36 ** 4], [T0, 0.0000001],
  ].map(([now, r]) => ({ input: { now, r }, output: incidentId(now!, () => r!) }));

  out.isIncidentKind = ["unclean-shutdown", "leftover-processes", "session-unrecoverable", "engine-unreachable", "agent-child-failed", "recovery-exhausted", "", "made-up", "Unclean-Shutdown", "toString", "__proto__"]
    .map((v) => ({ input: { v }, output: isIncidentKind(v) }));
  out.isIncidentOutcome = ["recovered", "not-recovered", "pending", "", "Recovered", "not recovered", "hasOwnProperty", "constructor", "pending ", "ünknown"]
    .map((v) => ({ input: { v }, output: isIncidentOutcome(v) }));

  const inputs: [string, IncidentInput, number, number, string | null][] = [
    ["base", base(), T0, 0.5, null],
    ["fixed id", base({ outcome: "recovered" }), T0, 0.5, "20260101T000000Z-abcd"],
    ["no events, now 0", base({ events: [], home: undefined }), 0, 0, null],
    ["events unsorted", base({ events: [{ at: T0 + 5, what: "second" }, { at: T0, what: "first sk-ABCDEFGHIJK" }, { at: 0, what: "zero" }] }), T0, 0.1, null],
    ["processes", base({ kind: "leftover-processes", outcome: "not-recovered", processes: [
      { pid: 4242, name: "lucid|engine", role: "engine", startedAt: "2026-01-01T00:00:00Z", action: "stopped" },
      { pid: 7, name: `${HOME}\\omp.exe`, role: "agent (omp)", action: "stop-failed" },
      { pid: 8, name: "w", role: "speech (whisper)", action: "left-running" },
    ] }), T0, 0.3, null],
    ["logs with diag and fences", base({ kind: "engine-unreachable", logs: [
      { name: "engine.log", text: "up\n[ASKSAGE_DIAG] raw\n```code```\ntoken=zzzzzzzzzz" },
      { name: `${HOME}\\lucid-acp.log`, text: "" },
    ] }), T0, 0.9, null],
    ["log clipped", base({ kind: "agent-child-failed", logs: [{ name: "big.log", text: `OLDEST${"é".repeat(12_100)}NEWEST` }] }), T0, 0.2, null],
    ["log at limit", base({ kind: "recovery-exhausted", logs: [{ name: "edge.log", text: "y".repeat(12_000) }] }), T0, 0.2, null],
    ["issue clipped", base({ kind: "session-unrecoverable", events: Array.from({ length: 120 }, (_, n) => ({ at: T0 + n, what: `event ${n} ünïcode 🙂` })) }), T0, 0.4, null],
    ["unicode summary", base({ summary: "  日本語 summary with /home/carol/x and me@x.io  ", product: "Lucid 🙂", version: "Bearer abcdefghij" }), T0, 0.6, null],
    ["empty strings", base({ product: "", version: "", platform: "", arch: "", summary: "", events: [], home: "" }), 1, 0, null],
  ];
  out.buildIncident = inputs.map(([, input, now, r, fixedId]) => ({
    input: { input: nul(input), now, r, fixedId },
    output: nul(buildIncident(input, now, () => r, fixedId ?? undefined)),
  }));

  const urlCases: [string, string, string | null][] = [
    ["", "", null],
    ["[incident] t", "body", null],
    ["a b+c&d=e", "line1\nline2", null],
    ["ünïcode 🙂", "日本語", null],
    ["%20 already", "100% sure #hash ?q", null],
    ["*-._~", "!'()", null],
    ["t", "b", "other/repo"],
    ["t", "b", ""],
    ["quote\"s", "back\\slash/slash", null],
    ["tab\tcr\r", "\u0001", null],
  ];
  out.issueUrl = urlCases.map(([issueTitle, issueBody, repo]) => ({
    input: { issueTitle, issueBody, repo },
    output: issueUrl({ issueTitle, issueBody }, repo ?? undefined),
  }));
  return out;
}
