// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/local_file_target.ts: is a browser target a local file? No imports, so the renderer can use it.

/** P-EGRESS.2 (ADR-0094): a browser/open tool may be pointed at a LOCAL file (a filesystem path or a
 *  `file://` URL) rather than a website. That is not a network reach in the usual sense (but a rendered
 *  local HTML page CAN still load remote resources), so we keep PROMPTING; we just present it accurately
 *  (a local-file open, not a website visit) and never persist a host decision for it. Pure, conservative:
 *  only an explicit `file://` or a clearly-absolute local path counts; anything ambiguous (a bare host, a
 *  relative path, any other scheme) is NOT local, so it falls through to the normal egress prompt. */
export function isLocalFileTarget(target: string): boolean {
  if (!target) return false;
  const t = target.trim();
  if (/^file:\/\//i.test(t)) return true;             // explicit file URL
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) return false; // any other scheme (http(s), ftp, …) → not local
  if (/^[A-Za-z]:[\\/]/.test(t)) return true;          // Windows drive path: C:\… or C:/…
  if (/^\\\\/.test(t)) return true;                    // Windows UNC: \\server\share
  if (/^~[\\/]/.test(t)) return true;                  // home-relative: ~/…
  if (/^\//.test(t)) return true;                      // POSIX absolute: /…
  return false;
}
