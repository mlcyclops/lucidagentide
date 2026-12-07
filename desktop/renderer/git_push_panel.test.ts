// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-GITPUSH.1 (ADR-0794): when the commit panel offers Create PR. Behavior only: offered for a signed-in gh, no pull
// request and a pushed branch with nothing left to push; a hint only when a push has to come first.

import { describe, expect, test } from "bun:test";
import type { PrView } from "../git_ai.ts";
import type { PushView } from "../git_push.ts";
import { prDraftNote, prOffer } from "./git_push_panel.ts";

const SHA = "b".repeat(40);
const ready: PrView = { gh: "ready", pr: null, note: "" };
const pushed: PushView = {
  state: "ready", branch: "feat/x", remote: "origin", upstream: { remote: "origin", branch: "feat/x", gone: false, sha: SHA },
  ahead: 0, behind: 0, defaultBranch: "main", url: "https://github.com/a/b.git", urlKey: "k", urlWas: "", prePush: false, canPush: false, canForce: false, text: "",
};

describe("Create PR offer", () => {
  test("offered for a signed-in gh, no PR and a pushed branch", () => {
    expect(prOffer(ready, pushed)).toEqual({ offer: true, hint: "" });
  });

  test("not offered while anything is unknown, gh is not ready, or a PR exists; those states add no hint", () => {
    expect(prOffer(null, pushed).offer).toBe(false);
    expect(prOffer(ready, null).offer).toBe(false);
    for (const gh of ["missing", "signed-out"] as const) expect(prOffer({ ...ready, gh }, pushed)).toEqual({ offer: false, hint: "" });
    const pr = { number: 7, url: "https://github.com/a/b/pull/7", title: "t", branch: "feat/x", state: "OPEN" };
    expect(prOffer({ ...ready, pr }, pushed)).toEqual({ offer: false, hint: "" });
    expect(prOffer(ready, { ...pushed, state: "detached", upstream: null })).toEqual({ offer: false, hint: "" });
  });

  test("a branch that is not pushed, or has commits to push, gets a hint instead", () => {
    for (const push of [{ ...pushed, upstream: null }, { ...pushed, upstream: { ...pushed.upstream!, gone: true } }, { ...pushed, ahead: 2 }]) {
      const o = prOffer(ready, push);
      expect(o.offer).toBe(false);
      expect(o.hint.length).toBeGreaterThan(0);
    }
  });

  test("the draft note differs when commits were left out or the input was cut", () => {
    const whole = prDraftNote({ truncated: false, commits: 3, total: 3 });
    const fewer = prDraftNote({ truncated: true, commits: 50, total: 80 });
    const cut = prDraftNote({ truncated: true, commits: 3, total: 3 });
    expect(new Set([whole, fewer, cut]).size).toBe(3);
    expect(fewer).toContain("80");
  });
});
