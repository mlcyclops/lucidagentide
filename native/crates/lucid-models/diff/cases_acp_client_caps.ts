// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/acp_client_caps.ts.
// - ACP_INTERACTIVE_CLIENT_CAPS: a constant (Rust: nullary fn), one case, in = null.
// - advertisesElicitationForm: in = the wire value (JSON only, so `undefined` and functions are not representable;
//   a JSON-dropped `undefined` member would change the key set, so none appear here).
import { ACP_INTERACTIVE_CLIENT_CAPS, advertisesElicitationForm } from "../../../../desktop/acp_client_caps.ts";

const INPUTS: unknown[] = [
  null,
  0,
  1,
  "",
  "caps",
  "elicitation",
  true,
  false,
  [],
  ["elicitation"],
  [{ elicitation: { form: {} } }],
  {},
  { fs: { readTextFile: false, writeTextFile: false } },
  { elicitation: { form: {} } },
  { elicitation: { form: null } },
  { elicitation: { form: false } },
  { elicitation: { form: 0 } },
  { elicitation: { form: "" } },
  { elicitation: { form: [] } },
  { elicitation: { Form: {} } },
  { elicitation: { "form ": {} } },
  { elicitation: { forms: {} } },
  { elicitation: {} },
  { elicitation: null },
  { elicitation: "form" },
  { elicitation: 1 },
  { elicitation: 0 },
  { elicitation: true },
  { elicitation: false },
  { elicitation: "" },
  { elicitation: [] },
  { elicitation: ["form"] },
  { elicitation: [{ form: {} }] },
  { Elicitation: { form: {} } },
  { "élicitation": { form: {} } },
  { elicitation: { "fórm": {} } },
  { elicitation: { form: {}, url: {} }, fs: {} },
  { nested: { elicitation: { form: {} } } },
  ACP_INTERACTIVE_CLIENT_CAPS,
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    acp_interactive_client_caps: [{ in: null, out: ACP_INTERACTIVE_CLIENT_CAPS }],
    advertises_elicitation_form: INPUTS.map((x) => ({ in: x, out: advertisesElicitationForm(x) })),
  };
}
