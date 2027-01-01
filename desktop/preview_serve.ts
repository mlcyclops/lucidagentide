// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preview_serve.ts: the document /api/preview/serve answers with, for the route in dev.ts and for the
// differential test of the Rust engine's copy (native/crates/lucid-engine/src/preview_files/frame.rs).

import { readFileSync } from "node:fs";
import { dirname } from "node:path";
import { insideDir } from "./ask_lucid_images.ts"; // P-ASKLUCID.9
import { injectPreviewBridge, injectPreviewShim, injectPreviewZoom } from "./preview_bridge.ts"; // Preview sandbox bridges
import { readPreviewFile, toFsPath } from "./preview_file.ts";
import { injectBlockedRefsBanner, inlinePreviewAssets, previewTextDocument } from "./preview_inline.ts";
import { PREVIEW_FRAME_CSP } from "./preview_resolve.ts"; // P-PREVIEW.4b: per-frame CSP for the served preview doc

/** `target`: the `path` of the request, trimmed. `askImagesDir`: where Ask Lucid's edited images are. */
export function previewServeResponse(target: string, askImagesDir: string): Response {
  const r = readPreviewFile(target);
  const headers: Record<string, string> = {
    "content-type": "text/html; charset=utf-8",
    "cache-control": "no-store",
    "content-security-policy": PREVIEW_FRAME_CSP,
    "x-content-type-options": "nosniff",
  };
  if (r.ok) {
    // Images need a document host for sandbox wheel routing; PDFs retain their native viewer.
    if (r.bytes) {
      if (r.kind === "image") {
        const data = Buffer.from(r.bytes).toString("base64");
        // P-ASKLUCID.9 (ADR-0600): an image Ask Lucid edited asks the host for its own right-click menu (Save
        // image as, Copy path, Show in folder). The frame is opaque-origin, so the host cannot see the click;
        // the message is only a request, and the host acts only for its Ask Lucid tab's frame.
        const askMenu = insideDir(askImagesDir, toFsPath(target))
          ? `<script>addEventListener('contextmenu',function(e){e.preventDefault();try{parent.postMessage({__lucid:'preview-image-menu',x:e.clientX,y:e.clientY},'*')}catch(_){}},true)</script>`
          : "";
        const image = `<!doctype html><html><head><meta charset="utf-8"><title>Preview image</title><style>html,body{margin:0;min-height:100%;background:#fff}img{display:block;max-width:100%;height:auto}</style></head><body><img alt="Preview image" src="data:${r.mime};base64,${data}">${askMenu}</body></html>`;
        return new Response(injectPreviewZoom(image), { headers });
      }
      return new Response(r.bytes, { headers: { ...headers, "content-type": r.mime } });
    }
    // P-PREVIEW.12: text-ish kinds (markdown, txt, json, csv, log, yaml, xml, ...) are wrapped in a
    // minimal readable document by previewTextDocument. This is the core of the reported bug: a model
    // that wrote a markdown report or a JSON payload previously got "not an .html/.svg file" and had
    // no way to show its own work. html/svg pass through it untouched.
    let body = (r.kind === "html" || r.kind === "svg") ? r.html : previewTextDocument(r.kind, r.html, r.label);
    if (r.kind === "html") {
      // P-PREVIEW.4c (ADR-0096): fold the app's OWN relative assets (css/js/img/fonts) inline so a
      // MULTI-FILE app renders under the opaque-origin, egress-blocked frame CSP. HTML only (an .svg is
      // self-contained); best-effort, a read failure just serves the raw HTML (the CSP blocks the ref).
      try {
        body = inlinePreviewAssets(body, dirname(toFsPath(target)), {
          readText: (pp) => readFileSync(pp, "utf8"),
          readBytes: (pp) => readFileSync(pp),
        });
      } catch { /* serve raw HTML on any inlining failure */ }
      // P-PREVIEW.13: the EARLY environment shim. Injected right after <head>, so it is the FIRST
      // script in the document and runs BEFORE the page's own code. It hands the page an in-memory
      // localStorage/sessionStorage (the frame's origin is opaque, so the real ones THROW and an
      // uncaught throw kills the rest of the script - the "styled but dead page" bug), installs the
      // error capture early enough to actually see that first throw, and shows a banner when one
      // happens so a blank frame is never silent. Injection ORDER does not matter here, only
      // document position, which injectPreviewShim owns.
      body = injectPreviewShim(body);
      // P-PREVIEW.6b (ADR-0153): inject the read-only DOM-inspect bridge (inline JS, CSP-allowed; egress
      // still blocked by connect-src 'none'). Only for HTML: an .svg is self-contained + has no DOM to
      // inspect. It answers postMessage queries from the LUCID renderer; it never mutates or evals.
      body = injectPreviewBridge(body);
      // P-PREVIEW.12: LAST, and only for HTML. The frame CSP allows no remote origins, so a CDN
      // <script src>, a remote <img>, a webfont or a fetch() dies silently and the user sees a blank
      // page with no explanation. This banner names what was refused and what to do instead. It runs
      // after inlining, so anything successfully folded in locally is no longer reported as blocked,
      // and it is never injected into an .svg (which has no place to put it).
      body = injectBlockedRefsBanner(body);
    }
    body = injectPreviewZoom(body, r.kind === "svg");
    // svg keeps its own image/svg+xml MIME: served as text/html a browser would render the markup
    // as text rather than as an image.
    return new Response(body, { headers: r.kind === "svg" ? { ...headers, "content-type": r.mime } : headers });
  }
  const safe = r.error.replace(/[<>&]/g, (c) => ({ "<": "&lt;", ">": "&gt;", "&": "&amp;" }[c]!));
  return new Response(
    `<!doctype html><meta charset="utf-8"><body style="margin:0;font:14px system-ui;color:#9aa;background:#0b0b10;padding:1.25rem">Can't preview this file - ${safe}.</body>`,
    { status: 200, headers },
  );
}
