// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: a page that is one frame, with the attributes the frame has in app.ts.

export function mountFrame(f: { sandbox: string; allow: string; title: string; src: string }): void {
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", f.sandbox);
  frame.allow = f.allow;
  frame.referrerPolicy = "no-referrer";
  frame.style.cssText = "position:fixed;inset:0;width:100%;height:100%;border:0";
  frame.title = f.title;
  frame.src = f.src;
  frame.addEventListener("load", () => frame.focus());
  document.body.replaceChildren(frame);
}
