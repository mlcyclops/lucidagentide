// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/answer.rs, from the real TS modules.
import { sectionizeAnswer } from "../../../../desktop/renderer/answer_sections.ts";
import { classifyTool, interleaveChips, toolChip } from "../../../../desktop/renderer/answer_chips.ts";

const md = [
  "## C#\nbody", "#### four\nx", "##\n", "##   \nx", "## #\nx", "# A ##  \n---\n***\n___\n\u2500\u2500\u2500\nb",
  "intro\r\n## T\r\n```\n## no\n```\nend", "  ## indented\nx", "### x ### y\nz", "\t#tab\n",
];
const tools = ["Read", "lsp", "LS", "list_dir", "web_fetch", "create_file", "subagent", "", "  ", "Delegate"];
const chip = toolChip("read", "x");
const inter = [
  ["a\n\nb\n\nc", [3, 1, 7]], ["x\n\n```\n\ny\n```\n\nz", [4, 0]], ["p\n\n\n\nq", [2]],
] as const;
const out = {
  sections: md.map((m) => ({ md: m, out: sectionizeAnswer(m) })),
  tools: tools.map((t) => ({ name: t, kind: classifyTool(t), k: toolChip(t, " d ").k })),
  interleave: inter.map(([m, offs]) => ({
    md: m, offsets: offs,
    out: interleaveChips(m, offs.map((o, i) => ({ offset: o, chip, data: i }))).map((p) => (p.kind === "prose" ? p.md : p.data)),
  })),
};
await Bun.write(new URL("./answer.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
