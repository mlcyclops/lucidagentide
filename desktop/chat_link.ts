// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0869: the engine chooses the workspace, never the Markdown or the renderer.
import { realpath, stat } from "node:fs/promises";
import { isAbsolute, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { previewKindOf } from "./preview_resolve.ts";
import { previewMaxBytes } from "./preview_file.ts";

export type ChatLink = { path: string; preview: boolean } | { error: string };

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
    const name = /^file:\/\//i.test(raw) ? fileURLToPath(raw) : decodeURIComponent(raw).replaceAll("\\", "/");
    if (!name || /[\x00-\x1f]/.test(name) || name.replace(/^[a-z]:[\\/]/i, "").includes(":")) return invalid;
    // Reject foreign drives and shares before a filesystem lookup can contact them.
    path = resolve(root, name);
    if (!inside(root, path)) return invalid;
  } catch { return invalid; }
  try {
    const [base, file] = await Promise.all([realpath(root), realpath(path)]);
    if (!inside(base, file)) return invalid;
    const info = await stat(file);
    if (!info.isFile()) return { error: "That path is not a file." };
    const kind = previewKindOf(file);
    if (kind && info.size > previewMaxBytes(kind)) return { error: "That file is too large to preview." };
    return { path: file, preview: !!kind };
  } catch { return { error: "File not found or unreadable in this workspace." }; }
}
