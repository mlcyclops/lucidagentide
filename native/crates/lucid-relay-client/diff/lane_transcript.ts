// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for lane_transcript: imports the original TS and records inputs plus outputs. Rows are
// built from a seeded pick of names, details, code and inputs, so every body source and copy branch is hit.
import { laneChip, laneChipBody, laneToolDoing, mintId, settleToolRow, transcriptCopyText, turnCopyText, turnReplyText, type LaneToolRow, type LaneTurnRow } from "../../../../desktop/renderer/lane_transcript.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  for (const [prefix, seq] of [["t", 0], ["  lane ", 12], ["\ufeff", 3], ["x", -0.5], ["x", -7.9], ["x", 1e15]] as [string, number][]) {
    out.push({ fn: "mintId", input: [prefix, seq], output: mintId(prefix, seq) });
  }

  let seed = 23;
  const rand = (n: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return (seed >> 16) % n;
  };
  const pick = <T>(list: T[]): T => list[rand(list.length)]!;
  const names = ["", "  ", "bash", "read", "edit", "write", "execute", "Tool  X"];
  const details = ["", " ", "a.ts", "two   words\nhere", "execute", "\ufeff"];
  const inputs = [undefined, "", "  ", "ls -la", "  a\n\n    b  ", "{\"path\":\"p.ts\"}", "{\"cmd\":", "q".repeat(5000), "q".repeat(4095) + "\u{1f600}tail"];
  const codes = [
    undefined,
    { path: "a.ts" },
    { path: "a.ts", content: " " },
    { path: "a.ts", content: "l1\nl2\n" },
    { path: " ", patch: "[a#1]\nSWAP 1.=1:\n+x\n-y\n\u2212z\n ctx\n" },
    { path: "a.ts", patch: "", content: "c" },
    { path: "a.ts", patch: " ", oldText: "o", newText: "n" },
    { path: "a.ts", oldText: "a\nb", newText: "a\n+c\n-d" },
    { path: "a.ts", oldText: "-gone" },
    { path: "a.ts", newText: "  " },
    { path: "a.ts", content: Array.from({ length: 401 }, (_, i) => `r${i}`).join("\n") },
  ];
  const row = (i: number): LaneToolRow => ({
    id: `c${i}`,
    name: pick(names),
    detail: pick(details),
    code: pick(codes),
    input: pick(inputs),
    intent: rand(6) === 0 ? "Doing it" : undefined,
    status: rand(5) === 0 ? "failed" : undefined,
    open: false,
  });

  // Each code and each input on its own, so none depends on the draw.
  const rows: LaneToolRow[] = [
    ...codes.map((code, i) => ({ id: `k${i}`, name: "edit", detail: "d", code, open: false })),
    ...inputs.map((input, i) => ({ id: `n${i}`, name: "bash", detail: "d", input, open: false })),
    ...Array.from({ length: 60 }, (_, i) => row(i)),
  ];
  for (const t of rows) {
    const body = laneChipBody(t);
    const chip = laneChip(t);
    out.push({
      fn: "row",
      input: t,
      output: {
        chip: { ...chip, detail: chip.detail.toWellFormed() },
        body: body?.kind === "input" ? { kind: "input", text: body.text.toWellFormed() } : body,
        doing: laneToolDoing(t).toWellFormed(),
        copy: turnCopyText({ id: "t", role: "assistant", text: "", tools: [t] }).toWellFormed(),
      },
    });
  }

  const texts = ["", "  ", "\n answer \n", "plain", "a\n\nb"];
  for (let i = 0; i < 40; i++) {
    const turns: LaneTurnRow[] = Array.from({ length: rand(4) }, (_, j) => ({
      id: `t${j}`,
      role: pick(["user", "assistant"] as const),
      text: pick(texts),
      thinking: pick([undefined, " ", "why\n\nbecause "]),
      tools: rand(3) === 0 ? [{ id: "c", name: "read", detail: "f", open: false }] : [],
      error: pick([undefined, "  ", "bad\n  thing"]),
      images: pick([undefined, [], ["data:a"], ["data:a", "data:b"]]),
    }));
    const live = rand(2) === 0 ? undefined : { text: pick(texts), thinking: pick([undefined, "hm"]), tools: rand(2) === 0 ? [] : [{ id: "c", name: "bash", detail: "ls", input: "ls", open: false }] };
    out.push({
      fn: "transcript",
      input: { turns, live: live ?? null },
      output: { all: transcriptCopyText(turns, live), turns: turns.map(turnCopyText), replies: turns.map(turnReplyText) },
    });
  }

  for (const [callId, status, elapsed] of [["a", "done", 5], ["a", "failed", -1], ["a", "done", 0], ["b", "done", undefined], ["zz", "failed", 1], ["", "done", 1]] as [string, "done" | "failed", number | undefined][]) {
    const list: LaneToolRow[] = [
      { id: "1", name: "n", detail: "d", open: false },
      { id: "2", name: "n", detail: "d", callId: "a", status: "open", open: false },
      { id: "3", name: "n", detail: "d", callId: "b", elapsedMs: 9, open: false },
      { id: "4", name: "n", detail: "d", callId: "a", open: false },
    ];
    const found = settleToolRow(list, callId, status, elapsed);
    out.push({ fn: "settle", input: [callId, status, elapsed ?? null], output: { found, rows: list.map((r) => [r.status ?? null, r.elapsedMs ?? null]) } });
  }
  return out;
}
