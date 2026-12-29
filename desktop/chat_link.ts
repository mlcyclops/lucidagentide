// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0869: the engine chooses the workspace, never the Markdown or the renderer.
import { realpath, stat } from "node:fs/promises";
import { extname, isAbsolute, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { previewKindOf } from "./preview_resolve.ts";
import { previewMaxBytes } from "./preview_file.ts";

const mediaTypes: Readonly<Record<string, string>> = {
  ".mp4": "video/mp4", ".webm": "video/webm", ".mov": "video/quicktime",
  ".mp3": "audio/mpeg", ".m4a": "audio/mp4", ".ogg": "audio/ogg", ".wav": "audio/wav",
};

export type ChatLink = { path: string; preview: boolean } | { error: string }
  | { path: string; media: string; outside: boolean };

function inside(root: string, path: string): boolean {
  const rel = relative(root, path);
  return !!rel && rel !== ".." && !rel.startsWith(".." + sep) && !isAbsolute(rel);
}

export async function resolveChatLink(root: string | undefined, href: string): Promise<ChatLink> {
  if (!root || !isAbsolute(root)) return { error: "This chat has no active workspace." };
  const invalid = { error: "Choose a file inside this chat's workspace." };
  let path: string;
  try {
    // Split before decoding so an encoded # in a filename stays part of the name.
    const raw = href.trim().split(/[?#]/, 1)[0]!.replace(/^(file|[a-z])%3a/i, "$1:");
    const name = (/^file:\/\//i.test(raw) ? fileURLToPath(raw) : decodeURIComponent(raw)).replaceAll("\\", "/");
    if (!name || name.startsWith("//") || /[\x00-\x1f\u202a-\u202e\u2066-\u2069]/.test(name) || name.replace(/^[a-z]:\//i, "").includes(":")) return invalid;
    path = resolve(root, name);
    if (!inside(root, path)) {
      // Only an explicit local media destination can be proposed. No stat, link traversal or
      // network lookup on a Markdown click, even when the file is on another drive.
      const media = mediaTypes[extname(path).toLowerCase()];
      const absolute = process.platform === "win32" ? /^[a-z]:\//i.test(name) : name.startsWith("/");
      return media && absolute && !name.split("/").includes("..") ? { path, media, outside: true } : invalid;
    }
  } catch { return invalid; }
  try {
    const [base, file] = await Promise.all([realpath(root), realpath(path)]);
    if (!inside(base, file)) return invalid;
    const info = await stat(file);
    if (!info.isFile()) return { error: "That path is not a file." };
    const media = mediaTypes[extname(file).toLowerCase()];
    if (media) return { path: file, media, outside: false };
    const kind = previewKindOf(file);
    if (kind && info.size > previewMaxBytes(kind)) return { error: "That file is too large to preview." };
    return { path: file, preview: !!kind };
  } catch { return { error: "File not found or unreadable in this workspace." }; }
}

// UI-only. Recheck the original href and chat on each seek. An outside file must be the
// exact local path shown in the confirmation, not a redirect through a junction or symlink.
export async function chatMediaResponse(root: string | undefined, url: URL, range: string | null): Promise<Response> {
  const link = await resolveChatLink(root, url.searchParams.get("href") ?? "");
  if (!("media" in link) || link.path !== url.searchParams.get("path") || (link.outside && url.searchParams.get("outside") !== "yes")) {
    return new Response(null, { status: 403 });
  }
  try {
    if (link.outside && (relative(link.path, await realpath(link.path)) || !(await stat(link.path)).isFile())) {
      return new Response(null, { status: 403 });
    }
    const file = Bun.file(link.path);
    const size = file.size;
    const headers = new Headers({ "content-type": link.media, "accept-ranges": "bytes", "cache-control": "no-store",
      "x-content-type-options": "nosniff", "content-security-policy": "sandbox" });
    if (!range) return new Response(file, { headers });
    const match = /^bytes=(\d*)-(\d*)$/.exec(range);
    const start = match?.[1] ? Number(match[1]) : Math.max(0, size - Number(match?.[2]));
    const end = match?.[2] && match[1] ? Math.min(size - 1, Number(match[2])) : size - 1;
    if (!match || start > end) return new Response(null, { status: 416, headers: { "content-range": `bytes */${size}` } });
    headers.set("content-range", `bytes ${start}-${end}/${size}`);
    return new Response(file.slice(start, end + 1), { status: 206, headers });
  } catch { return new Response(null, { status: 404 }); }
}
