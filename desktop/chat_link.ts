// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0869: the engine chooses the workspace, never the Markdown or the renderer.
import { realpath, stat } from "node:fs/promises";
import { extname, isAbsolute, join, parse, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { previewKindOf } from "./preview_resolve.ts";
import { previewMaxBytes } from "./preview_file.ts";

const mediaTypes: Readonly<Record<string, string>> = {
  ".mp4": "video/mp4", ".webm": "video/webm", ".mov": "video/quicktime",
  ".mp3": "audio/mpeg", ".m4a": "audio/mp4", ".ogg": "audio/ogg", ".wav": "audio/wav",
};

// A document may be offered to the system viewer, never read through the editor or media route.
const documents = new Set([
  ".pdf", ".docx", ".xlsx", ".pptx", ".odt", ".ods", ".odp", ".rtf", ".txt", ".md", ".csv", ".tsv",
  ".json", ".html", ".htm", ".zip", ".png", ".jpg", ".jpeg", ".gif", ".webp",
]);

export type ChatLink = { path: string; preview: boolean } | { error: string }
  | { path: string; media: string; outside: boolean }
  | { path: string; document: true; outside: boolean; confirmed: boolean };

// No filesystem contact for a path on another share. A workspace on a NAS can link to its own share.
export function sameChatShare(root: string, name: string): boolean {
  const share = (s: string) => /^\/\/([^/?#.][^/:]*\/[^/:]+)\//.exec(s.replaceAll("\\", "/"))?.[1]?.toLowerCase();
  const dest = share(name);
  return !!dest && dest === share(root);
}

function validWindowsName(name: string): boolean {
  return !name.replace(/^[a-z]:\//i, "").split("/").some(part => part !== "." && part !== ".." &&
    (/[<>:"|?*]|[ .]$/.test(part) || /^(?:con|prn|aux|nul|com[1-9¹²³]|lpt[1-9¹²³])(?:\.|$)/i.test(part)));
}

function inside(root: string, path: string): boolean {
  const rel = relative(root, path);
  return !!rel && rel !== ".." && !rel.startsWith(".." + sep) && !isAbsolute(rel);
}

/** Whether `path` is a file that no link or junction leads elsewhere. A mapped drive (`N:`) is no redirect: only the
 *  way from its root on counts. */
async function exactFile(path: string): Promise<boolean> {
  const drive = parse(path).root;
  const [top, real, info] = await Promise.all([realpath(drive), realpath(path), stat(path)]);
  return info.isFile() && !relative(join(top, path.slice(drive.length)), real);
}

export async function resolveChatLink(root: string | undefined, href: string,
  options: { confirmedPath?: string; blockSystemOpen?: boolean } = {}): Promise<ChatLink> {
  if (!root || !isAbsolute(root)) return { error: "This chat has no active workspace." };
  const invalid = { error: "Choose a file inside this chat's workspace." };
  let path: string;
  try {
    // Check the original segments before fileURLToPath collapses a URL's dot segments.
    const raw = href.trim().split(/[?#]/, 1)[0]!.replace(/^(file|[a-z])%3a/i, "$1:");
    const decoded = decodeURIComponent(raw).replaceAll("\\", "/");
    const fileUrl = /^file:\/\//i.test(raw);
    const traversal = decoded.split("/").includes("..");
    if (fileUrl && traversal || /[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(decoded)) return invalid;
    const name = fileUrl ? fileURLToPath(raw).replaceAll("\\", "/") : decoded;
    const windows = process.platform === "win32";
    const share = name.startsWith("//");
    if (!name || (share && (!windows || !sameChatShare(root, name))) ||
        (windows ? !validWindowsName(name) : name.includes(":"))) return invalid;
    path = resolve(root, name);
    const outside = !inside(root, path);
    const ext = extname(path).toLowerCase();
    if (outside) {
      const absolute = windows ? share || /^[a-z]:\//i.test(name) : name.startsWith("/");
      if (!absolute || traversal) return invalid;
      const media = mediaTypes[ext];
      if (media && !share) return { path, media, outside: true };
      if (!documents.has(ext)) return invalid;
    }
    // Office files and archives inside the workspace also need a viewer, not the text editor.
    if (outside || (documents.has(ext) && !previewKindOf(path))) {
      if (options.blockSystemOpen) return { error: "Opening documents in another app is disabled by policy." };
      // The trusted workspace itself may have a short Windows name (for example RUNNER~1).
      // Expand only that prefix before displaying it. Never follow a link in the document's suffix.
      if (!outside) path = resolve(await realpath(root), relative(root, path));
      if (options.confirmedPath === undefined) return { path, document: true, outside, confirmed: false };
      if (options.confirmedPath !== path || !await exactFile(path)) {
        return { error: "The requested file is missing, redirected or has changed." };
      }
      return { path, document: true, outside, confirmed: true };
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
    if (link.outside && !await exactFile(link.path)) return new Response(null, { status: 403 });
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
