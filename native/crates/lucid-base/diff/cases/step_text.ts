// Differential cases for desktop/step_text.ts: scripted turns. A step is a text chunk (string), a tool
// call (null) or "reset" ({ reset: true }); the output is what each step returned (null for tool/reset).
import { StepTextJoiner } from "../../../../../desktop/step_text.ts";

type Step = string | null | { reset: true };
const R: Step = { reset: true };

const scripts: Step[][] = [
  ["Evaluating the ", "surfaces.", null, null, "Running the ", "server.", null, "Done."],
  [null, "First.", null, "\nSecond."],
  ["Old answer.", null, R, "New answer."],
  [],
  [""],
  ["a", null, "", "b"],
  ["a", null, "  \nb"],
  ["a", null, "\t\t\nb"],
  ["a", null, "\r\nb"],
  ["a", null, " x\n"],
  ["a", null, "\n"],
  [null, null, "x", null],
  ["caf\u00e9", null, "\u65e5\u672c\u8a9e", null, "\ud83d\ude80 launch"],
  ["C:\\path\\to", null, "/usr/bin"],
  ["a", R, null, "b", null, R, "c"],
  ["a", null, "\u00a0\nb"],
  ["a\n", null, "b"],
];

export function cases(): unknown {
  return scripts.map((steps) => {
    const j = new StepTextJoiner();
    const out = steps.map((s) => {
      if (s === null) { j.tool(); return null; }
      if (typeof s === "object") { j.reset(); return null; }
      return j.text(s);
    });
    return { fn: "StepTextJoiner", input: steps, output: out };
  });
}
