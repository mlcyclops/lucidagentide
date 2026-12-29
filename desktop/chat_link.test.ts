// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { chatMediaResponse, resolveChatLink } from "./chat_link.ts";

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

function mediaUrl(href: string, path: string, approved = false): URL {
  const url = new URL("http://localhost/api/chat/media");
  url.searchParams.set("href", href);
  url.searchParams.set("path", path);
  if (approved) url.searchParams.set("outside", "yes");
  return url;
}

test("an absolute movie outside the chat needs confirmation of that exact file, never a workspace grant", async () => {
  const movie = join(realpathSync.native(other), "city film #1.mp4");
  const href = pathToFileURL(movie).href.replace("file:", "file%3A");
  // No lookup just to offer playback: the target does not even exist yet.
  expect(await resolveChatLink(root, href)).toEqual({ path: movie, media: "video/mp4", outside: true });
  writeFileSync(movie, "0123456789");
  expect((await chatMediaResponse(root, mediaUrl(href, movie), null)).status).toBe(403);
  expect((await chatMediaResponse(root, mediaUrl(href, movie + ".mp4", true), null)).status).toBe(403);
  expect((await chatMediaResponse(undefined, mediaUrl(href, movie, true), null)).status).toBe(403);
  const url = mediaUrl(href, movie, true);
  const part = await chatMediaResponse(root, url, "bytes=3-6");
  expect(part.status).toBe(206);
  expect(part.headers.get("content-range")).toBe("bytes 3-6/10");
  expect(part.headers.get("content-type")).toBe("video/mp4");
  expect(await part.text()).toBe("3456");
  expect(await (await chatMediaResponse(root, url, "bytes=-2")).text()).toBe("89");
  expect(await (await chatMediaResponse(root, url, "bytes=8-")).text()).toBe("89");
  for (const range of ["bytes=99-", "bytes=6-2", "bytes=-", "bytes=0-1,2-4"]) {
    expect((await chatMediaResponse(root, url, range)).status).toBe(416);
  }
});

test("media inside the workspace plays directly, but traversal, shares and non-media stay blocked", async () => {
  const movie = join(realpathSync.native(root), "film.MP4");
  writeFileSync(movie, "video");
  expect(await resolveChatLink(root, "film.MP4")).toEqual({ path: movie, media: "video/mp4", outside: false });
  expect(await (await chatMediaResponse(root, mediaUrl("film.MP4", movie), null)).text()).toBe("video");
  for (const href of ["../project-other/x.mp4", "file://host/share/x.mp4", "//host/share/x.mp4", "%5C%5Chost%5Cshare%5Cx.mp4", join(other, "foo.mp4.exe"), join(other, "x:stream.mp4")]) {
    expect(await resolveChatLink(root, href)).toHaveProperty("error");
  }
  expect((await chatMediaResponse(root, mediaUrl("app.ts", join(root, "app.ts"), true), null)).status).toBe(403);
});

test("a directory link cannot redirect a chat link outside the workspace", async () => {
  symlinkSync(other, join(root, "redirect"), process.platform === "win32" ? "junction" : "dir");
  expect(await resolveChatLink(root, "redirect/outside.md")).toHaveProperty("error");
  writeFileSync(join(other, "file.mp4"), "secret");
  expect(await resolveChatLink(root, "redirect/file.mp4")).toHaveProperty("error");
  symlinkSync(other, join(tmp, "other-link"), process.platform === "win32" ? "junction" : "dir");
  const indirect = join(tmp, "other-link", "file.mp4");
  expect((await chatMediaResponse(root, mediaUrl(indirect, indirect, true), null)).status).toBe(403);
});
