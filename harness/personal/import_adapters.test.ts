// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/import_adapters.test.ts - the xAI Grok export adapter (prod-grok-backend.json).
// xAI publishes no spec, so the fixture mirrors the observed shape: an OBJECT root, Mongo extended-JSON
// dates mixed with ISO strings, mixed sender casing, and `model` filled on human turns too.

import { expect, test } from "bun:test";
import { cleanGrokText, detectVendor, grokTimeMs, parseExport } from "./import_adapters.ts";

const mongo = (ms: number) => ({ $date: { $numberLong: String(ms) } });
const TIE = "2023-11-14T22:13:25.000Z"; // 1700000005000 ms, later than both mongo-dated turns

const grokExport = {
  conversations: [
    {
      conversation: { id: "c1", title: "Rust chat", create_time: "2023-11-14T22:13:20.000Z", modify_time: TIE },
      responses: [
        // Out of order on purpose: the adapter sorts by time.
        { response: { _id: "r3", sender: "ASSISTANT", model: "grok-3", create_time: mongo(1700000002000),
          message: "Sure. <grok:render type=\"render_inline_citation\"><argument name=\"citation_id\">1</argument></grok:render>Use cargo." } },
        { response: { _id: "r1", sender: "human", model: "grok-3", create_time: mongo(1700000001000), message: "How do I build Rust?" } },
        { response: { _id: "r2", sender: "assistant", model: "grok-3", create_time: mongo(1700000003000), message: "   " } }, // dropped
        // Same-ms tie: the human turn sorts before the reply even though it is listed second with a later id.
        { response: { _id: "r5", sender: "assistant", model: "grok-3", create_time: TIE, message: "Tie reply" } },
        { response: { _id: "r6", sender: "human", model: "grok-3", create_time: TIE, message: "Tie question" } },
      ],
    },
    { conversation: { id: "c2", title: "Nothing said" }, responses: [{ response: { _id: "x", sender: "human", message: "" } }] }, // dropped
    {
      conversation: { id: "c3", title: "" },
      responses: [{ response: { _id: "a1", sender: "human", create_time: TIE,
        message: "<xaiArtifact artifact_id=\"9\" title=\"notes.md\" contentType=\"text/markdown\">Artifact body</xaiArtifact>" } }],
    },
  ],
  projects: [],
  tasks: [],
  media_posts: [],
};

test("detectVendor recognizes the Grok object root and leaves the array vendors alone", () => {
  expect(detectVendor(grokExport)).toBe("grok");
  expect(detectVendor({ conversations: [], projects: [] })).toBe("grok");
  expect(detectVendor({ conversations: [{ title: "no responses" }] })).toBe(null);
  expect(detectVendor({ foo: 1 })).toBe(null);
});

test("parseExport reads Grok: sender decides the role, time then human-first ordering, empties dropped", () => {
  const { vendor, conversations } = parseExport(grokExport);
  expect(vendor).toBe("grok");
  expect(conversations).toHaveLength(2); // c2 had only an empty message
  const [rust, art] = conversations;
  expect(rust!.title).toBe("Rust chat");
  expect(rust!.messages).toEqual([
    { role: "user", text: "How do I build Rust?" },
    { role: "assistant", text: "Sure. Use cargo." }, // ASSISTANT casing accepted, render card stripped
    { role: "user", text: "Tie question" },
    { role: "assistant", text: "Tie reply" },
  ]);
  expect(art!.title).toBe("Untitled");
  expect(art!.messages).toEqual([{ role: "user", text: "Artifact body" }]);
});

test("a Grok hint on a non-Grok shape throws instead of guessing", () => {
  expect(() => parseExport([{ mapping: {} }], "grok")).toThrow(/Grok export/);
});

test("grokTimeMs reads mongo, ISO, numeric-string and number timestamps; unreadable is 0", () => {
  expect(grokTimeMs(mongo(1700000001000))).toBe(1700000001000);
  expect(grokTimeMs({ $date: TIE })).toBe(1700000005000);
  expect(grokTimeMs(TIE)).toBe(1700000005000);
  expect(grokTimeMs("1700000001000")).toBe(1700000001000);
  expect(grokTimeMs(42)).toBe(42);
  expect(grokTimeMs("not a date")).toBe(0);
  expect(grokTimeMs(null)).toBe(0);
});

test("cleanGrokText strips render cards (paired and self-closing) and unwraps artifacts", () => {
  expect(cleanGrokText("a<grok:render type=\"x\">card</grok:render>b")).toBe("ab");
  expect(cleanGrokText("a<grok:render type=\"x\"/>b")).toBe("ab");
  expect(cleanGrokText("<xaiArtifact title=\"t\">\ncode\n</xaiArtifact>")).toBe("code");
});
