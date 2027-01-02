// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-SETUX.1 (ADR-0617): the UX PR gate decision. Pure inputs only: no git, no network.

import { describe, expect, test } from "bun:test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { UX_CHECKLIST, checkboxes, evaluateUxGate, isUiPath, loadPromptBars, naReason, parseAddedLines, promptBarsLine, stackPulls, uxSection } from "./ux_pr_gate.ts";

const EM = "\u2014";
const TEMPLATE = readFileSync(join(import.meta.dir, "..", ".github", "pull_request_template.md"), "utf8");

function body(checked: (key: string) => boolean): string {
  const boxes = UX_CHECKLIST.map((i) => `- [${checked(i.key) ? "x" : " "}] **${i.key}**: ${i.text}`);
  return ["## Summary", "Rework settings.", "", "## UX review", ...boxes, "", "## Tests", "- [ ] unrelated box"].join("\n");
}
const allChecked = body(() => true);

describe("isUiPath", () => {
  test("renderer sources, top-level desktop html and mockups are UI", () => {
    for (const p of ["desktop/renderer/app.ts", "desktop/renderer/styles.css", "desktop/renderer/scenes/torch.ts",
      "desktop/renderer/index.html", "desktop/index.html", "mockups/provider_hub.html", ".\\desktop\\renderer\\ui.ts"]) {
      expect(isUiPath(p)).toBe(true);
    }
  });
  test("tests, generated bundles, vendor and non-UI trees are not", () => {
    for (const p of ["desktop/renderer/app.test.ts", "desktop/renderer/app.bundle.js", "desktop/renderer/vendor/katex/katex.js",
      "desktop/dev.ts", "desktop/sub/page.html", "harness/contracts.ts", "tools/ux_pr_gate.ts", "docs/UX-REVIEW.md"]) {
      expect(isUiPath(p)).toBe(false);
    }
  });
});

describe("evaluateUxGate: checklist", () => {
  test("no UI file changed: skipped, passes with an empty body", () => {
    const r = evaluateUxGate({ changedFiles: ["harness/x.ts", "desktop/renderer/x.test.ts"], prBody: "", addedLines: [] });
    expect(r).toMatchObject({ ok: true, mode: "skip", uiFiles: [] });
  });
  test("UI change with no section and no N/A fails", () => {
    const r = evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: "## Summary\nstuff", addedLines: [] });
    expect(r.ok).toBe(false);
    expect(r.mode).toBe("checklist");
    expect(r.errors[0]).toContain("no \"## UX review\" section");
  });
  test("every box checked passes; boxes outside the section are ignored", () => {
    const r = evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: allChecked, addedLines: [] });
    expect(r).toMatchObject({ ok: true, mode: "checklist", uiFiles: ["desktop/renderer/app.ts"] });
  });
  test("one unchecked box fails and names it", () => {
    const r = evaluateUxGate({ changedFiles: ["mockups/a.html"], prBody: body((k) => k !== "Z-order"), addedLines: [] });
    expect(r.ok).toBe(false);
    expect(r.errors).toEqual(["UX review: \"Z-order\" is not checked."]);
  });
  test("a deleted item is reported missing (cannot pass by trimming the list)", () => {
    const trimmed = allChecked.split("\n").filter((l) => !l.includes("**Served bytes**")).join("\n");
    const r = evaluateUxGate({ changedFiles: ["desktop/index.html"], prBody: trimmed, addedLines: [] });
    expect(r.errors).toEqual(["UX review: the \"Served bytes\" checkbox is missing."]);
  });
  test("boxes inside an HTML comment do not count", () => {
    const hidden = allChecked.replace("## UX review\n", "## UX review\n<!--\n") + "\n-->";
    expect(evaluateUxGate({ changedFiles: ["desktop/renderer/ui.ts"], prBody: hidden, addedLines: [] }).ok).toBe(false);
  });
  test("CRLF bodies (GitHub web editor) parse", () => {
    const r = evaluateUxGate({ changedFiles: ["desktop/renderer/ui.ts"], prBody: allChecked.replace(/\n/g, "\r\n"), addedLines: [] });
    expect(r.ok).toBe(true);
  });
});

describe("evaluateUxGate: N/A", () => {
  test("an explicit N/A with a reason passes", () => {
    const r = evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: "Fix a typo in a comment.\n\nUX: N/A (comment-only change)", addedLines: [] });
    expect(r).toMatchObject({ ok: true, mode: "na" });
    expect(naReason("- **UX:** n/a (renamed a private helper)")).toBe("renamed a private helper");
  });
  test("placeholder, empty or commented-out N/A does not count", () => {
    for (const b of ["UX: N/A (reason)", "UX: N/A ()", "UX: N/A (why)", "<!-- UX: N/A (no visible change) -->"]) {
      expect(naReason(b)).toBeNull();
      expect(evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: b, addedLines: [] }).ok).toBe(false);
    }
  });
});

describe("em dash scan", () => {
  const diff = [
    "diff --git a/desktop/renderer/app.ts b/desktop/renderer/app.ts",
    "index 111..222 100644",
    "--- a/desktop/renderer/app.ts",
    "+++ b/desktop/renderer/app.ts",
    "@@ -10,0 +11,2 @@ function x() {",
    `+  toast("Saved ${EM} done");`,
    "+  ok();",
    "@@ -40 +42 @@",
    `-  old ${EM} line`,
    "+++counter;",
    "diff --git a/desktop/renderer/app.test.ts b/desktop/renderer/app.test.ts",
    "--- a/desktop/renderer/app.test.ts",
    "+++ b/desktop/renderer/app.test.ts",
    "@@ -1 +1 @@",
    `+// ${EM} tests are not UI`,
    "diff --git a/desktop/renderer/gone.ts b/desktop/renderer/gone.ts",
    "--- a/desktop/renderer/gone.ts",
    "+++ /dev/null",
    "@@ -1 +0,0 @@",
    `-gone ${EM}`,
  ].join("\n");

  test("parseAddedLines tracks files and new-side line numbers, skips deletions", () => {
    expect(parseAddedLines(diff)).toEqual([
      { file: "desktop/renderer/app.ts", line: 11, text: `  toast("Saved ${EM} done");` },
      { file: "desktop/renderer/app.ts", line: 12, text: "  ok();" },
      { file: "desktop/renderer/app.ts", line: 42, text: "++counter;" },
      { file: "desktop/renderer/app.test.ts", line: 1, text: `// ${EM} tests are not UI` },
    ]);
  });
  test("context lines advance the counter", () => {
    const d = "diff --git a/mockups/a.html b/mockups/a.html\n+++ b/mockups/a.html\n@@ -1,3 +1,4 @@\n ctx\n+new\n ctx\n+again";
    expect(parseAddedLines(d).map((a) => a.line)).toEqual([2, 4]);
  });
  test("an added em dash in a UI file fails with file:line even when N/A is declared", () => {
    const r = evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: "UX: N/A (string fix only)", addedLines: parseAddedLines(diff) });
    expect(r.ok).toBe(false);
    expect(r.mode).toBe("na");
    expect(r.errors).toHaveLength(1);
    expect(r.errors[0]).toStartWith("desktop/renderer/app.ts:11:");
  });
});

describe("prompt bars (P-PROMPTBARS.1, invariant #13)", () => {
  const reg = loadPromptBars();
  const ids = reg.bars.map((b) => b.id);
  const ROOT = join(import.meta.dir, "..");
  const added = (file: string, text: string) => [{ file, line: 7, text }];
  const gate = (changedFiles: string[], prBody: string, addedLines = [] as { file: string; line: number; text: string }[]) =>
    evaluateUxGate({ changedFiles, prBody: `UX: N/A (engine only)\n${prBody}`, addedLines, promptBars: reg });

  test("a shared attach file with no Prompt bars line fails and names the file", () => {
    const r = gate(["harness/knowledge/pdf.ts"], "## Summary\nfix");
    expect(r.ok).toBe(false);
    expect(r.promptBars).toEqual(["harness/knowledge/pdf.ts (shared by every prompt bar)"]);
    expect(r.errors[0]).toContain("no \"Prompt bars:\" line");
  });
  test("a fix on one bar's own controls must account for every other bar", () => {
    const lines = added("desktop/renderer/fleet_grid.ts", "  const plus = $(\"[data-fleet-plus]\", card);");
    const one = gate(["desktop/renderer/fleet_grid.ts"], "Prompt bars: fleet-lane (fixed)", lines);
    expect(one.ok).toBe(false);
    expect(one.errors[0]).toContain(ids.filter((id) => id !== "fleet-lane").join(", "));
    const each = gate(["desktop/renderer/fleet_grid.ts"], `Prompt bars: ${ids.map((id) => `${id} (covered)`).join("; ")}`, lines);
    expect(each.ok).toBe(true);
    expect(gate(["desktop/renderer/fleet_grid.ts"], "- **Prompt bars:** all, each one checked", lines).ok).toBe(true);
  });
  test("a bar module change that is not prompt-bar code, or a commented-out line, does not count", () => {
    expect(gate(["desktop/renderer/app.ts"], "", added("desktop/renderer/app.ts", "  paintRail();")).promptBars).toEqual([]);
    expect(promptBarsLine("<!-- Prompt bars: all -->\nPrompt bars:")).toBeNull();
  });
  test("the registry matches the code: modules and shared files exist, each bar's controls are in its module", () => {
    for (const f of [...reg.bars.map((b) => b.module), ...reg.shared]) expect(existsSync(join(ROOT, f))).toBe(true);
    for (const bar of reg.bars) {
      const src = readFileSync(join(ROOT, bar.module), "utf8");
      for (const sel of Object.values(bar.ui)) expect(src.includes(sel.replace(/^[#.[]|]$/g, ""))).toBe(true);
    }
  });
  test("every renderer module that builds a file tray, a + menu or a Dictate button is a registered bar (a new bar must be added)", () => {
    const dir = join(ROOT, "desktop", "renderer");
    const known = new Set([...reg.bars.map((b) => b.module), ...reg.shared]);
    const builders = readdirSync(dir).filter((f) => f.endsWith(".ts") && !f.endsWith(".test.ts"))
      .filter((f) => /\b(createAttachTray|plusMenuItems|toggleDictation)\(/.test(readFileSync(join(dir, f), "utf8")))
      .map((f) => `desktop/renderer/${f}`);
    expect(builders.filter((f) => !known.has(f))).toEqual([]);
  }, 30_000); // reads every renderer module (app.ts alone is ~23k lines); bun's 5s default timed out under a loaded full run
});

describe("stackPulls: one label on the top PR stands for the whole stack", () => {
  const pull = (number: number, stack: { number: number } | null) => ({ number, state: "open", body: `body ${number}`, base: { ref: "b" }, head: { sha: "s" }, stack });
  const api = (stack: { number: number; state: string }[]) => async (path: string) =>
    path === "stacks/9" ? { pull_requests: stack } : pull(Number(path.split("/")[1]), path === "pulls/7" ? null : { number: 9 });
  const open = (number: number) => ({ number, state: "open" });

  test("every open PR below the labelled one, lowest first, with its own body; none above it", async () => {
    const prs = await stackPulls(3, api([{ number: 1, state: "closed" }, open(2), open(3), open(4)]));
    expect(prs.map((p) => [p.number, p.body])).toEqual([[2, "body 2"], [3, "body 3"]]);
  });
  test("a PR outside a stack is checked alone; a stack that does not list the PR is an error, not a pass", async () => {
    expect((await stackPulls(7, api([]))).map((p) => p.number)).toEqual([7]);
    await expect(stackPulls(3, api([open(2)]))).rejects.toThrow("does not list #3");
  });
});

describe("pull_request_template.md stays in sync with the gate", () => {
  test("the template carries every item as an unchecked box in a UX review section", () => {
    const section = uxSection(TEMPLATE);
    expect(section).not.toBeNull();
    const boxes = checkboxes(section!);
    for (const item of UX_CHECKLIST) {
      expect(boxes.some((b) => !b.checked && b.text.replace(/^[*_`\s]+/, "").startsWith(item.key))).toBe(true);
    }
  });
  test("an untouched template fails a UI PR; the N/A hint inside it is a comment, not an answer", () => {
    expect(naReason(TEMPLATE)).toBeNull();
    expect(evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: TEMPLATE, addedLines: [] }).ok).toBe(false);
  });
  test("the template, ticked, passes", () => {
    const ticked = TEMPLATE.replace(/^(\s*[-*]\s+)\[ \]/gm, "$1[x]");
    expect(evaluateUxGate({ changedFiles: ["desktop/renderer/app.ts"], prBody: ticked, addedLines: [] }).ok).toBe(true);
  });
  test("gate sources and docs carry no em dash", () => {
    for (const f of ["tools/ux_pr_gate.ts", "tools/ux_pr_gate.test.ts", ".github/pull_request_template.md", "docs/UX-PR-CHECKLIST.md", "docs/UX-REVIEW.md"]) {
      expect(readFileSync(join(import.meta.dir, "..", f), "utf8").includes(EM)).toBe(false);
    }
  });
});
