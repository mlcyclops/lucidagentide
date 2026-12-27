// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden pairs for native/crates/lucid-ui/src/areas/chat/queue.rs, from the real TS module.
// Run: bun native/fixtures/lucid-ui/chat/gen_queue.ts
import { addQueued, mainCheckoutCwd, parallelPushNotice, parallelPushPrompt, parallelPushRefusal, pushLaneName, pushNowRoute, pushRecovery, stageSignature, type PushSource } from "../../../../desktop/renderer/queue_model.ts";

const cwds = ["", "/a/b", "C:\\r.lucid-worktrees\\s\\x", "/r.LUCID-WORKTREES/s", "/r.lucid-worktrees//x", "/a/r.lucid-worktrees/s/t.lucid-worktrees/u/v", "r.lucid-worktrees/s", "/x.lucid-worktrees/"];
const lanes: [string, string, string[]][] = [["lane", "api", []], ["lane", " API-Push-7 ", ["api-push-1"]], ["master", "x", ["MAIN-PUSH-1", "main-push-2"]], ["lane", "-push-", []], ["lane", "-push-3", []], ["lane", "a-push-x", []]];
const codes = ["idle", "cap", "unreachable", "unknown-target", "too-long", "empty", "no-target"] as const;
const reasons = ["", "x", "élan vital"];
const ctxs = [[false, false], [true, false], [false, true], [true, true]];
const src: PushSource[] = [{ kind: "lane", name: "api", cwd: "", model: "m" }, { kind: "master", name: "main", cwd: "/r", model: "m" }];
const out = {
  cwd: cwds.map((i) => ({ in: i, out: mainCheckoutCwd(i) })),
  laneName: lanes.map(([kind, name, existing]) => ({ kind, name, existing, out: pushLaneName({ kind: kind as "lane", name }, existing) })),
  recovery: codes.flatMap((code) => reasons.flatMap((reason) => ctxs.map(([draft, own]) => ({ code, reason, draft, own, out: pushRecovery(code, reason, { draft: draft!, ownTurnOpen: own! }) })))),
  refusal: [undefined, "", " cpu hot.. ", "Already."].flatMap((reason) => [undefined, "no-repo"].flatMap((code) => [[true, 0], [false, 0], [true, 2]].map(([canSteer, images]) => ({ reason: reason ?? null, code: code ?? null, canSteer, images, out: parallelPushRefusal({ reason, code }, { canSteer: canSteer as boolean, images: images as number }) })))),
  route: [[false, "", 0], [true, " ", 0], [true, "", 3], [true, "/r", 1]].map(([running, cwd, images]) => ({ running, cwd, images, out: pushNowRoute({ running: running as boolean, cwd: cwd as string, images: images as number }) })),
  notice: src.flatMap((s, si) => [undefined, "", "b/1"].flatMap((branch) => [true, false].map((busy) => ({ src: si, branch: branch ?? null, busy, out: parallelPushNotice(s, "l-push-1", { branch, busy }) })))),
  prompt: src.flatMap((s, si) => [undefined, "", "/w"].map((path) => ({ src: si, path: path ?? null, out: parallelPushPrompt(s, { branch: "br", path }, "do\nit") }))),
  sig: [["", [], []], ["a\"\\\n\t\u0001é", [{ data: "QUJD", mimeType: "image/png" }, { data: "", mimeType: "x" }], ["f1", "f\"2"]]].map(([text, images, ids]) => ({ text, images, ids, out: stageSignature(text as string, images as never, ids as string[]) })),
  add: [["", 0], ["  a  ", 0], ["b", 0], ["b", 1], ["c", 0]].map(([text, n]) => {
    const r = addQueued([{ text: "b", mode: "hold" }], text as string, "hold", { cap: 2, atts: n ? [{ id: "i", dataUrl: "", mimeType: "image/png", bytes: 1 }] : [] });
    return { text, atts: n, ok: r.ok, reason: r.reason ?? null, len: r.items.length };
  }),
};
await Bun.write(new URL("./queue.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
