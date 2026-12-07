// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Issue #786: the push target (arrow icon + slug) is ONE element, .rc-push, so the title bar can hide it whole
// when it cannot show about 6 characters. An arrow left behind without its slug is the bug.

import { expect, test } from "bun:test";
import { repoChipHtml } from "./repo_chip.ts";
import type { RepoView } from "./bridge.ts";

const v = {
  root: "/r/demo", name: "demo", branch: "main", head: "abc1234", worktree: false, remotes: 1,
  push: { remote: "origin", host: "github.com", provider: "github", owner: "acme", repo: "demo", webUrl: "https://github.com/acme/demo" },
} as unknown as RepoView;

const pushSpan = /<span class="rc-push">(.*?)<\/span><\/span>/s;

test("full chip wraps the arrow and the slug together in .rc-push", () => {
  const html = repoChipHtml(v, "full");
  const m = html.match(pushSpan);
  expect(m).not.toBeNull();
  expect(m![1]).toContain('class="rc-slug"');
  expect(m![1]).toContain("<svg");
  // nothing of the push target sits outside the wrapper
  expect(html.replace(pushSpan, "").includes("rc-slug")).toBe(false);
  expect(html).toContain('class="rc-name"');
  expect(html).toContain('class="rc-branch"');
});

test("push variant wraps the arrow too; compact has no push target", () => {
  expect(repoChipHtml(v, "push")).toMatch(pushSpan);
  expect(repoChipHtml(v, "compact")).not.toContain("rc-push");
  expect(repoChipHtml(v, "compact")).not.toContain("rc-slug");
});
