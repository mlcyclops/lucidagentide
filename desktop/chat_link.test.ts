// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { chatMediaResponse, resolveChatLink, sameChatShare } from "./chat_link.ts";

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

test("missing, malformed and relative escapes do not resolve", async () => {
  for (const href of ["docs", "gone.md", "%ZZ", "#top", "%00.md", "https://example.org/x", "//other/share/x", "../project-other/outside.md", "%2e%2e%5cproject-other%5coutside.md"]) {
    expect(await resolveChatLink(root, href)).toHaveProperty("error");
  }
  expect(await resolveChatLink(undefined, "app.ts")).toHaveProperty("error");
});

test("an outside document needs a second request for the exact path; no grants, media or redirects", async () => {
  const path = join(realpathSync.native(other), "report #2.PDF");
  const href = pathToFileURL(path).href.replace("file:", "file%3A");
  const proposal = { document: true, outside: true, path, confirmed: false };
  expect(await resolveChatLink(root, href)).toEqual(proposal); // Does not exist yet.
  expect(await resolveChatLink(root, href, { confirmedPath: path })).toHaveProperty("error");
  writeFileSync(path, "report");
  expect(await resolveChatLink(root, href, { confirmedPath: path + "x" })).toHaveProperty("error");
  expect(await resolveChatLink(root, href, { confirmedPath: path, blockSystemOpen: true })).toHaveProperty("error");
  expect(await resolveChatLink(undefined, href, { confirmedPath: path })).toHaveProperty("error");
  expect(await resolveChatLink(root, href, { confirmedPath: path })).toEqual({ ...proposal, confirmed: true });
  expect((await chatMediaResponse(root, mediaUrl(href, path, true), null)).status).toBe(403);
  expect(await resolveChatLink(root, href)).toEqual(proposal);
});

test("office files and archives never go to the text editor; scripts and disguised paths are not offered", async () => {
  for (const name of ["handout.docx", "results.xlsx", "slides.pptx", "bundle.zip"]) {
    const path = join(realpathSync.native(root), name);
    writeFileSync(path, "document");
    expect(await resolveChatLink(root, name)).toEqual({ document: true, path, outside: false, confirmed: false });
    expect(await resolveChatLink(root, name, { confirmedPath: path })).toHaveProperty("confirmed", true);
  }
  for (const bad of ["x.pdf.exe", "x.docm", "x.lnk", "x.url", "x.bat", "x.ps1", "x.pdf:zone", "secret%00.pdf", "s%E2%80%AE.pdf"]) {
    expect(await resolveChatLink(root, join(other, bad))).toHaveProperty("error");
  }
  for (const bad of ["file:///tmp/a/%2e%2e/b.pdf", "file://other/share/document.pdf", "//other/share/document.docx", "%5C%5Cother%5Cshare%5Cdoc.pdf"]) {
    expect(await resolveChatLink(root, bad)).toHaveProperty("error");
  }
  const redirect = join(tmp, "linked-folder");
  symlinkSync(other, redirect, process.platform === "win32" ? "junction" : "dir");
  const indirect = join(redirect, "outside.md");
  expect(await resolveChatLink(root, indirect, { confirmedPath: indirect })).toHaveProperty("error");
  const directory = join(other, "not-a-file.pdf");
  mkdirSync(directory);
  expect(await resolveChatLink(root, directory, { confirmedPath: directory })).toHaveProperty("error");
});

test("a workspace alias expands before approval, but a redirected document still cannot open", async () => {
  const alias = join(tmp, "workspace-alias");
  const linkType = process.platform === "win32" ? "junction" : "dir";
  symlinkSync(root, alias, linkType);
  const path = join(realpathSync.native(root), "docs", "summary.docx");
  writeFileSync(path, "report");
  const href = "docs/summary.docx";
  expect(await resolveChatLink(alias, href)).toEqual({ document: true, path, outside: false, confirmed: false });
  expect(await resolveChatLink(alias, href, { confirmedPath: path })).toHaveProperty("confirmed", true);
  symlinkSync(other, join(root, "moved"), linkType);
  writeFileSync(join(other, "summary.docx"), "different report");
  const moved = join(realpathSync.native(root), "moved", "summary.docx");
  expect(await resolveChatLink(alias, "moved/summary.docx", { confirmedPath: moved })).toHaveProperty("error");
});

test("a share is not trusted because it has a matching prefix or server", () => {
  const base = "\\\\storage\\Team Files\\project";
  expect(sameChatShare(base, "//STORAGE/Team Files/exports/report.pdf")).toBe(true);
  for (const path of ["//storage/Team Files 2/report.pdf", "//storage/Other/report.pdf", "//other/Team Files/report.pdf", "//?/C:/report.pdf"]) {
    expect(sameChatShare(base, path)).toBe(false);
  }
  expect(sameChatShare("C:/project", "//storage/Team Files/report.pdf")).toBe(false);
});

if (process.platform === "win32") test("a Windows drive and a workspace share can propose a document without contacting it", async () => {
  const base = "\\\\storage\\Team Files\\project";
  for (const href of ["file%3A//storage/Team%20Files/exports/guide.pdf", "//storage/Team%20Files/exports/guide.pdf"]) {
    expect(await resolveChatLink(base, href)).toEqual({ document: true, path: "\\\\storage\\Team Files\\exports\\guide.pdf", outside: true, confirmed: false });
  }
  expect(await resolveChatLink(base, "D%3A%5Cexports%5Cguide%20book.docx")).toEqual({ document: true, path: "D:\\exports\\guide book.docx", outside: true, confirmed: false });
  for (const bad of ["D:/aux.pdf", "D:/ads:stream.pdf", "D:/bad./guide.pdf", "D:guide.pdf", "\\\\.\\C:\\guide.pdf"]) {
    expect(await resolveChatLink(base, bad)).toHaveProperty("error");
  }
});

if (process.platform === "win32") test("a document or movie on a mapped drive opens, one behind a junction on it does not", async () => {
  const drive = [..."QRSTUVWXYZ"].map(l => l + ":").find(d => !existsSync(d + "\\"))!;
  expect(spawnSync("subst", [drive, other], { windowsHide: true }).status).toBe(0);
  try {
    for (const name of ["Mapped.pdf", "mapped.mp4"]) writeFileSync(join(other, name), "x");
    mkdirSync(join(other, "real"));
    writeFileSync(join(other, "real", "a.pdf"), "x");
    symlinkSync(join(other, "real"), join(other, "moved"), "junction");
    const open = async (path: string) => "confirmed" in await resolveChatLink(root, path, { confirmedPath: path });
    // The case of the name does not matter to Windows.
    for (const name of ["Mapped.pdf", "mapped.PDF", "real\\a.pdf"]) expect(await open(`${drive}\\${name}`)).toBe(true);
    expect(await open(`${drive}\\moved\\a.pdf`)).toBe(false);
    const movie = `${drive}\\mapped.mp4`;
    expect((await chatMediaResponse(root, mediaUrl(movie, movie, true), null)).status).toBe(200);
  } finally { spawnSync("subst", [drive, "/D"], { windowsHide: true }); }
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
