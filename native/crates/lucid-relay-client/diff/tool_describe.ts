// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for tool_describe: imports the original TS and records inputs plus outputs.
import { describeTool } from "../../../../desktop/renderer/tool_describe.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const add = (input: { name: string; kind?: string; title?: string; intent?: string; input?: string; path?: string }) => {
    const d = describeTool(input);
    // A cut inside a surrogate pair leaves a lone surrogate; the port shows U+FFFD, and serde_json cannot read one.
    out.push({ fn: "describeTool", input, output: { ...d, doing: d.doing.toWellFormed() } });
  };
  for (const name of ["read", "grep", "edit", "write", "bash", "fetch", "task", "other", ""]) {
    add({ name });
    add({ name, kind: "other", title: name });
    add({ name: "tool", kind: name });
  }
  for (const title of ["", "  ", "one", "two words", " Bash ", "Read\u00a0file", "a\ufeffb", "\ufeffbash\ufeff", "x\u0085y", "read file"]) {
    add({ name: "bash", title, input: "ls" });
    add({ name: "read file", kind: "Two Words", title });
  }
  for (const intent of ["", " ", "\ufeff", "do it", "\n x \n"]) add({ name: "bash", intent, title: "A title" });
  for (const path of ["", " ", "a.ts", "  b.ts \n"]) add({ name: "write", path, input: "fallback" });
  const inputs = [
    "", "   ", "\n\n  first \r\nsecond", "\ufeff\u00a0padded", "x".repeat(96), "x".repeat(97), "x".repeat(94) + "\u{1f600}zz", "\u{1f600}".repeat(48), "\u{1f600}".repeat(49),
    "{", "{}", "{ \"path\": 1 }", "{\"path\":\"  \",\"file_path\":\"f\"}", "{\"url\":\"u\",\"command\":\"c\"}", "{\"pattern\":\"p\\nq\"}", "{\"query\":\"q\\r\\nr\"}", "{\"name\":\"n\"}",
    "{\"path\":\"a\",\"path\":\"b\"}", "{\"path\":\"a\",\"path\":2}", "{\"path\":\"a\"} trailing", "{\"path\":\"a\",}", "{\"path\":\"\\ud83d\\ude00\"}", "{\"other\":\"\\ud83d\",\"path\":\"ok\"}",
    "{\"n\":1e400,\"path\":\"big\"}", "{\"nest\":" + "[".repeat(200) + "]".repeat(200) + ",\"path\":\"deep\"}", "{\"path\":\"" + "y".repeat(120) + "\"}", "[\"path\"]", "{\"Path\":\"A\"}",
  ];
  for (const input of inputs) add({ name: "read", input });
  return out;
}
