// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { resolveChatLink } from "./chat_link.ts";

const tmp = mkdtempSync(join(tmpdir(), "chat-link-"));
afterAll(() => rmSync(tmp, { recursive: true, force: true }));
const root = join(tmp, "project");
const other = root + "-other";
mkdirSync(join(root, "docs"), { recursive: true });
mkdirSync(other);
for (const name of ["docs/report #1.md", "index.html", "app.ts", "100%20.md"]) writeFileSync(join(root, name), "test");
writeFileSync(join(other, "outside.md"), "outside");

test("documents use Preview, source uses the editor, and URI components decode once", async () => {
  for (const [href, name, preview] of [
    ["docs/report%20%231.md#results", "docs/report #1.md", true],
    ["./docs/../index.html?src=chat", "index.html", true],
    ["100%2520.md", "100%20.md", true],
    ["app.ts#L7", "app.ts", false],
    [pathToFileURL(join(root, "app.ts")).href.replace(/^([a-z]+):/i, "$1%3A"), "app.ts", false],
    [join(root, "app.ts").replace(/^([a-z]+):/i, "$1%3A"), "app.ts", false],
  ] as const) {
    expect(await resolveChatLink(root, href)).toEqual({ path: realpathSync.native(join(root, name)), preview });
  }
});

test("missing, malformed and out-of-workspace targets do not resolve", async () => {
  for (const href of ["docs", "gone.md", "%ZZ", "#top", "%00.md", "https://example.org/x", "//other/share/x", "../project-other/outside.md", "%2e%2e%5cproject-other%5coutside.md", join(other, "outside.md")]) {
    expect(await resolveChatLink(root, href)).toHaveProperty("error");
  }
  expect(await resolveChatLink(undefined, "app.ts")).toHaveProperty("error");
});

test("a directory link cannot redirect a chat link outside the workspace", async () => {
  symlinkSync(other, join(root, "redirect"), process.platform === "win32" ? "junction" : "dir");
  expect(await resolveChatLink(root, "redirect/outside.md")).toHaveProperty("error");
});
