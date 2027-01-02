// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from "bun:test";
import { bindTranscript, offerDocument, transcriptOwner } from "./chat_document.ts";

const file = { path: "/exports/report.pdf", document: true, outside: true, confirmed: false } as const;

function press(switchLane = false, otherPath = false) {
  let choice: Parameters<Parameters<typeof offerDocument>[1]>[0] | undefined;
  const checks: unknown[] = [], opened: string[] = [], errors: string[] = [];
  let current = true;
  offerDocument({
    canRevealPath: () => true,
    chatFileLink: async (...args) => {
      checks.push(args);
      if (switchLane) current = false;
      return { ...file, path: otherPath ? "/other.pdf" : file.path, confirmed: true };
    },
    revealPath: async path => { opened.push(path); return true; },
  }, opts => { choice = opts; return () => {}; }, file, "file%3A///exports/report.pdf", "agent-id", () => current, msg => errors.push(msg));
  expect(choice!.path).toBe(file.path);
  expect(choice!.action).toBe("Open once");
  const action = (label: "Open once" | "Cancel") => label === "Cancel" ? choice!.cancel() : choice!.accept();
  return { checks, opened, errors, action };
}

test("Cancel touches no file; Open once rechecks the original lane and exact displayed path only once", async () => {
  const cancel = press();
  cancel.action("Cancel");
  cancel.action("Open once");
  expect(cancel.checks).toEqual([]);
  const open = press();
  expect(open.checks).toEqual([]);
  await Promise.all([open.action("Open once"), open.action("Open once")]);
  expect(open.checks).toEqual([["file%3A///exports/report.pdf", "agent-id", file.path]]);
  expect(open.opened).toEqual([file.path]);
});

test("a switched lane or changed response cannot launch a document", async () => {
  const stale = press(true), changed = press(false, true);
  for (const p of [stale, changed]) await p.action("Open once");
  expect(stale.opened).toEqual([]);
  expect(changed.opened).toEqual([]);
  expect(changed.errors).toHaveLength(1);
});

test("pane ownership comes from the host, never data attributes in reply markup", () => {
  const pane = { parentElement: null } as unknown as Element;
  const link = { parentElement: pane, dataset: { lane: "forged" } } as unknown as Element;
  expect(transcriptOwner(link)).toBeUndefined();
  bindTranscript(pane, "agent-id");
  expect(transcriptOwner(link)).toBe("agent-id");
  bindTranscript(pane, null);
  expect(transcriptOwner(link)).toBeNull();
});
