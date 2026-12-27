// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for answer_chips: imports the original TS and records inputs plus outputs. Markdown
// is assembled from a seeded pick of fragments (fences, blank lines, CRLF, astral chars).
import { chipsInterleave, classifyTool, interleaveChips, shouldInterleave, toolChip } from "../../../../desktop/renderer/answer_chips.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const name of ["", "edit", "AST_EDIT", "apply_patch", "write", "notebook", "create_file", "read", "read_list", "grep", "glob", "find", "ls", "lsp", "tools", "list_dir", "bash", "shell", "run", "exec", "command", "eval", "fetch", "web", "http", "browse", "task", "agent", "subagent", "delegate", "todo", "\u0130ditor"]) {
    out.push({ fn: "classifyTool", input: name, output: classifyTool(name) });
  }
  const details = ["", "  a \t b \n c  ", "\u00a0\ufeffx\u2028y\u0085z", "x".repeat(64), "x".repeat(65), "x".repeat(62) + " yz", "x".repeat(62) + " " + "y".repeat(9), "\u{1f600}".repeat(32), "\u{1f600}".repeat(33), "a" + "\u{1f600}".repeat(33)];
  const codes = [
    undefined,
    {},
    { content: "" },
    { content: "\n" },
    { content: "\n\n" },
    { content: "a\nb\n" },
    { patch: "" },
    { patch: "[f#1]\n+a\n-b", content: "ignored" },
    { content: "c", oldText: "ignored" },
    { oldText: "a\nb" },
    { newText: "a\nb" },
    { oldText: "a\nb\nc", newText: "a\nc\nd" },
  ];
  for (const [i, detail] of details.entries()) {
    const input = { name: ["bash", "", "  ", " Edit "][i % 4]!, detail, code: codes[i % codes.length] ?? null, failed: i % 3 === 0 };
    const chip = toolChip(input.name, input.detail, input.code ?? undefined, input.failed);
    // A cut inside a surrogate pair leaves a lone surrogate; the port shows U+FFFD, and serde_json cannot read one.
    out.push({ fn: "toolChip", input, output: { ...chip, detail: chip.detail.toWellFormed() } });
  }
  for (const code of codes) {
    const input = { name: "write", detail: "d", code: code ?? null, failed: false };
    out.push({ fn: "toolChip", input, output: toolChip(input.name, input.detail, code, false) });
  }

  let seed = 11;
  const rand = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return (seed >> 16) % n;
  };
  const fragments = ["alpha", "bravo \u{1f600}", "", "", "  ", "```ts", "```", "~~~", "  ```", "## H", "- item", "\u00a0", "\ufeff```", "x\r"];
  const chip = toolChip("read", "f");
  for (let i = 0; i < 120; i++) {
    const md = Array.from({ length: rand(10) }, () => fragments[rand(fragments.length)]).join(rand(8) === 0 ? "\r\n" : "\n");
    const marks = Array.from({ length: rand(4) }, (_, j) => ({ offset: rand(md.length + 4), chip, data: j }));
    const parts = interleaveChips(md, marks);
    out.push({
      fn: "interleaveChips",
      input: { md, offsets: marks.map((m) => m.offset) },
      output: {
        parts: parts.map((p) => (p.kind === "prose" ? p.md : p.data)),
        should: shouldInterleave(parts),
        chips: chipsInterleave(parts),
      },
    });
  }
  return out;
}
