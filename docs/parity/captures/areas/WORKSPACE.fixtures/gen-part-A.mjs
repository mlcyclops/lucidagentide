// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generator for docs/parity/captures/areas/WORKSPACE.part-A.manifest.json (rows WORKSPACE-001..136).
// node docs/parity/captures/areas/WORKSPACE.fixtures/gen-part-A.mjs
// The Preview path field needs absolute paths, so the manifest holds this checkout's absolute fixture path;
// rerun the generator in the checkout that captures. PARITY_WS_A_FIXTURES overrides the fixture folder.
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const FX = process.env.PARITY_WS_A_FIXTURES ?? join(HERE, "a");
const OUT = join(HERE, "..", "WORKSPACE.part-A.manifest.json");

const T = {
  previewRail: { role: "button", name: "Preview" },
  path: { role: "textbox", name: "Open a local file" },
  open: { role: "button", name: "Open" },
  frame: { role: "Iframe", name: "Your app preview", selector: "#prevFrame" },
  agentFrame: { role: "Iframe", name: "The agent's app preview", selector: "#prevFrameA" },
  kind: { role: "generic", name: "preview kind", selector: "#prevKind" },
  notice: { role: "generic", name: "preview notice", selector: "#prevNotice" },
  empty: { role: "generic", name: "preview empty message", selector: "#prevEmptyMsg" },
  body: { role: "generic", name: "preview body", selector: "#prevBody" },
  composer: { role: "textbox", name: "Message the agent" },
  toast: { role: "generic", name: "toast", selector: ".toast" },
};

const entries = [];
function entry(id, title, rows, extra = {}) {
  const e = { id: `WORKSPACE-A-${id}`, rows, title, setup: [], steps: [], still_at: "end", ...extra };
  const api = {
    e,
    step(s) { e.steps.push(s); return api; },
    settle(seconds) { return api.step({ do: "settle", seconds }); },
    click(target, more = {}) { return api.step({ do: "click", target, ...more }); },
    hover(target, more = {}) { return api.step({ do: "hover", target, ...more }); },
    key(keys) { return api.step({ do: "key", keys }); },
    waitFor(target, timeout_s = 30, state) { return api.step({ do: "wait_for", target, timeout_s, ...(state ? { state } : {}) }); },
    // Opens the Preview panel from the rail.
    preview() { return api.click(T.previewRail).settle(1.5); },
    // Types a path into the Preview path field and presses Open.
    openPath(p, seconds = 3) {
      api.click(T.path);
      api.key("Control+A");
      api.step({ do: "type", target: T.path, text: p });
      api.click(T.open);
      return api.settle(seconds);
    },
    still(name, target, caption) {
      (e.stills ??= []).push({ after_step: e.steps.length - 1, name, annotate: { ...(target.length ? { box: target } : { target }), caption } });
      return api;
    },
    main(target, caption) { e.annotate = { ...(Array.isArray(target) ? { box: target } : { target }), caption }; return api; },
  };
  entries.push(e);
  return api;
}

// ── Chrome browser relay card (Settings > Connectors) ────────────────────────────────────────────────
{
  const card = { role: "button", name: "Chrome browser relay" };
  const b = entry("RELAY-CARD", "Settings Chrome browser relay card: status, extension id, Copy, Install", [
    "WORKSPACE-027", "WORKSPACE-028", "WORKSPACE-033", "WORKSPACE-034", "WORKSPACE-035", "WORKSPACE-036", "WORKSPACE-042",
  ]);
  const cardBox = { role: "generic", name: "relay card", selector: '[data-sec="browserRelay"]' };
  b.click({ role: "button", name: "Settings" }).settle(1.5)
    .step({ do: "type", target: { role: "searchbox", name: "Search settings" }, text: "Chrome browser relay" }).settle(2)
    .still("search", card, "Settings search finds the Chrome browser relay card")
    .key("Enter").settle(2.5)
    .still("open", cardBox, "Relay card: status sub-line, status lines, extension id, Copy, Install, admin note")
    .click({ role: "button", name: "Copy the extension id", selector: "[data-brh-copy]" }).settle(0.8)
    .still("copied", T.toast, "Copy shows a Copied or Couldn't copy toast")
    .settle(4)
    .click({ role: "button", name: "Install the relay host", selector: '[data-brh-install="host"]' })
    .settle(0.3)
    .still("working", cardBox, "Install in progress: the button reads Working…")
    .waitFor(T.toast, 90).settle(1);
  b.main(T.toast, "Install result toast for the browser relay");
}

// ── Preview: multi-file app (served doc, inlining, storage shim) ─────────────────────────────────────
{
  const b = entry("PREVIEW-APP", "Preview renders a multi-file app: CSS, module JS and images inlined, storage shim", [
    "WORKSPACE-086", "WORKSPACE-090", "WORKSPACE-101", "WORKSPACE-102", "WORKSPACE-103", "WORKSPACE-104", "WORKSPACE-105", "WORKSPACE-109", "WORKSPACE-135",
    "APPA-148", "APPA-178", "APPC-014", "APPC-015",
  ]);
  b.preview().openPath(`${FX}/app/index.html`, 4)
    .still("index", T.frame, "index.html with its style.css, game.js and images inlined")
    .still("label", T.kind, "Header label names the previewed file")
    .openPath(`${FX}/app/wrapper.html`, 4);
  b.main(T.frame, "A wrapper page's iframe to a local .html is inlined and runs");
}

// ── Preview: remote assets blocked + banner ──────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-BLOCKED", "Preview has no network: banner names the blocked remote assets, × dismisses it", [
    "WORKSPACE-088", "WORKSPACE-106", "WORKSPACE-107", "WORKSPACE-108",
  ]);
  b.preview().openPath(`${FX}/cdn/index.html`, 4)
    .still("banner", T.frame, "Banner names blocked remote script, stylesheet, image, font, fetch")
    .click(T.frame, { at: { x: 0.985, y: 0.022 } }).settle(1.5);
  b.main(T.frame, "× (Dismiss this notice) removes the blocked-resources banner");
}

// ── Preview: sandbox probe ───────────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-SANDBOX", "Preview sandbox: scripts run, opaque origin, no popups, no network, no devices", [
    "WORKSPACE-087", "WORKSPACE-088", "WORKSPACE-089",
  ]);
  b.preview().openPath(`${FX}/sandbox/index.html`, 5);
  b.main(T.frame, "The page's own probe: no popups, network, camera, mic or location");
}

// ── Preview: script error banner ─────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-SCRIPT-ERROR", "A page whose script throws shows the red stopped-early banner; × closes it", [
    "WORKSPACE-111", "WORKSPACE-112",
  ]);
  b.preview().openPath(`${FX}/broken/index.html`, 4)
    .still("banner", T.frame, "Red banner: This preview stopped early, quoting the first error")
    .click(T.frame, { at: { x: 0.984, y: 0.025 } }).settle(1.5);
  b.main(T.frame, "× closes the stopped-early banner; the page stays");
}

// ── Preview: blank page notice, dismiss, fresh load clears ──────────────────────────────────────────
{
  const b = entry("PREVIEW-BLANK-NOTICE", "Blank page: The page rendered nothing notice, X dismisses, a fresh load clears it", [
    "WORKSPACE-117", "WORKSPACE-123", "WORKSPACE-124", "WORKSPACE-125", "APPA-177", "APPC-045", "APPC-046",
  ]);
  const close = { role: "button", name: "Dismiss", selector: "#prevNoticeClose" };
  b.preview().openPath(`${FX}/blank/index.html`, 5)
    .still("notice", T.notice, "Notice: The page rendered nothing, quoting the script error")
    .hover(close).settle(1)
    .still("dismiss-tip", close, "The notice's X, tip Dismiss")
    .click(close).settle(1)
    .still("dismissed", T.body, "X hides the notice")
    .openPath(`${FX}/blank/index.html`, 5)
    .still("again", T.notice, "Reopening the blank page shows the notice again")
    .openPath(`${FX}/app/index.html`, 4);
  b.main(T.body, "Opening another file clears the stale notice");
}

// ── Preview: Electron app notice + Run with Electron ─────────────────────────────────────────────────
{
  const b = entry("PREVIEW-ELECTRON", "Electron app page: notice with Run with Electron, launch toast", [
    "WORKSPACE-118", "WORKSPACE-119", "WORKSPACE-121", "WORKSPACE-126", "WORKSPACE-127", "APPC-042",
  ]);
  const run = { role: "button", name: "Run with Electron - opens outside LUCID" };
  b.preview().openPath(`${FX}/electron-app/index.html`, 5)
    .still("notice", T.notice, "This looks like an Electron app, with Run with Electron")
    .click(run).settle(1.5);
  b.main(T.toast, "Electron app launched, via the app's own Electron install");
}
{
  const b = entry("PREVIEW-ELECTRON-NORUNTIME", "Electron app with no runtime: the notice gives the npx electron command", [
    "WORKSPACE-118", "WORKSPACE-120", "WORKSPACE-126", "APPC-042", "APPC-044",
  ]);
  b.preview().openPath(`${FX}/electron-noruntime/index.html`, 5);
  b.main(T.notice, "No Electron runtime found here - run npx electron . in the app folder");
}

// ── Preview: markdown ────────────────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-MARKDOWN", "Markdown renders as a dark document; raw HTML and javascript: links stay text", [
    "WORKSPACE-090", "WORKSPACE-094", "WORKSPACE-095",
  ]);
  b.preview().openPath(`${FX}/docs/notes.md`, 4)
    .still("top", T.frame, "Headings, lists, task boxes, table and code fence in one column")
    .click(T.frame, { at: { x: 0.5, y: 0.5 } }).key("End").settle(1.5);
  b.main(T.frame, "Raw <script> and a javascript: link show as text; data: image allowed");
}

// ── Preview: file kinds ──────────────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-KINDS", "Previewable kinds: text kinds as monospace source, images, svg and pdf", [
    "WORKSPACE-090", "WORKSPACE-096",
  ]);
  b.preview();
  const kinds = [
    ["json", "data.json", "JSON as wrapped monospace source on a dark page"],
    ["csv", "orders.csv", "CSV as monospace source"],
    ["tsv", "orders.tsv", "TSV as monospace source"],
    ["log", "server.log", "A .log as wrapped monospace source"],
    ["yaml", "deploy.yaml", "YAML as monospace source"],
    ["xml", "feed.xml", "XML as monospace source"],
    ["toml", "config.toml", "TOML as monospace source"],
    ["ini", "settings.ini", "INI as monospace source"],
    ["txt", "readme.txt", "Plain text as monospace source"],
    ["svg", "logo.svg", "An .svg renders as an image"],
    ["png", "photo.png", "A .png renders"],
    ["webp", "photo.webp", "A .webp renders"],
    ["gif", "anim.gif", "A .gif renders"],
  ];
  for (const [name, file, cap] of kinds) b.openPath(`${FX}/kinds/${file}`, 2.5).still(name, T.frame, cap);
  b.openPath(`${FX}/kinds/report.pdf`, 5);
  b.main(T.frame, "A .pdf opens in the preview");
}

// ── Preview: size limits and error page ──────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-LIMITS", "Large text is truncated with a note; over-cap, missing and unsupported files get an error page", [
    "WORKSPACE-097", "WORKSPACE-098", "WORKSPACE-099",
  ]);
  b.preview().openPath(`${FX}/big/big.log`, 6)
    .click(T.frame, { at: { x: 0.5, y: 0.5 } }).key("Control+End").settle(2)
    .still("truncated", T.frame, "A 1.5 MB log ends with the [truncated at 1024 KB of 1536 KB] note")
    .openPath(`${FX}/big/huge.log`, 3)
    .still("too-large", T.frame, "A 6 MB log: Can't preview this file - over 5 MB")
    .openPath(`${FX}/missing/nothing-here.html`, 3)
    .still("not-found", T.frame, "A missing file: Can't preview this file - file not found")
    .openPath(`${FX}/kinds/app.scss`, 3);
  b.main(T.frame, "An .scss file: Can't preview this file - not previewable");
}

// ── Preview: path forms, quoted path ─────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-PATH-FORMS", "The path field takes spaced paths, file:// URLs with %20 and quoted paths", [
    "WORKSPACE-049", "WORKSPACE-134", "WORKSPACE-135", "APPA-165", "APPA-166", "APPD-178",
  ]);
  b.preview().openPath(`${FX}/space dir/my page.html`, 3.5)
    .still("spaces", T.frame, "A POSIX path with spaces in folder and file names")
    .openPath(`file://${FX}/space%20dir/my%20page.html`, 3.5)
    .still("file-url", T.path, "A file:// URL with percent-encoded spaces")
    .openPath(`"${FX}/app/index.html"`, 4);
  b.main(T.frame, "A path wrapped in double quotes still previews");
}

// ── Preview: links ───────────────────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-LINKS", "Links in a preview: #anchors scroll, relative links stay put, external links ask first", [
    "WORKSPACE-113", "WORKSPACE-114", "WORKSPACE-115", "WORKSPACE-116", "APPC-040",
  ]);
  b.preview().openPath(`${FX}/links/index.html`, 4)
    .still("page", T.frame, "A docs page with an #anchor, an external and a relative link")
    .click(T.frame, { at: { x: 0.1, y: 0.04 } }).settle(1.5)
    .still("anchor", T.frame, "The #anchor link scrolled the page to Part 3")
    .click(T.frame, { at: { x: 0.78, y: 0.04 } }).settle(1.5)
    .still("relative", T.frame, "The relative link does nothing: no navigation, no prompt")
    .click(T.frame, { at: { x: 0.45, y: 0.04 } }).settle(1.2)
    .still("prompt", T.toast, "External link asks: Open this preview link in your browser?")
    .click({ role: "button", name: "Cancel" }).settle(1.5);
  b.main(T.frame, "Cancel closes the prompt; nothing opens");
}

// ── Preview: remote URLs ─────────────────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-REMOTE", "Remote URLs: egress check, not approved, plain http never loads", [
    "WORKSPACE-129", "WORKSPACE-130", "WORKSPACE-131", "APPC-016", "APPC-017",
  ]);
  b.preview().click(T.path).step({ do: "type", target: T.path, text: "https://example.com/" }).click(T.open)
    .still("checking", T.empty, "Checking whether the site is approved to load…")
    .settle(3)
    .still("https", T.empty, "Remote site not approved for preview, with how to get approval")
    .openPath("http://example.com/", 3);
  b.main(T.empty, "Plain http is never loaded: not approved");
}
{
  const b = entry("PREVIEW-NOT-A-PATH", "A value that is not a path or URL is refused", ["WORKSPACE-133", "APPC-019"]);
  b.preview().openPath("not a path at all", 2.5);
  b.main(T.empty, "Can't preview that - not a local file or http(s) URL");
}

// ── Preview: fresh reload from disk ──────────────────────────────────────────────────────────────────
{
  const b = entry("PREVIEW-FRESH", "Reopening a file loads it fresh from disk", ["WORKSPACE-100"]);
  b.preview().openPath(`${FX}/live/live.html`, 3)
    .still("first", T.frame, "First open shows the file as it was on disk then")
    .settle(7)
    .openPath(`${FX}/live/live.html`, 3);
  b.main(T.frame, "Reopening after the file changed shows the new content");
}

// ── Preview: screenshot button in the browser build ──────────────────────────────────────────────────
{
  const shot = { role: "button", name: "Screenshot", selector: "#prevShot" };
  const b = entry("PREVIEW-SHOT-BROWSER", "Screenshot → chat is disabled in the browser build, with a tip", ["WORKSPACE-071", "APPA-155", "APPB-483"]);
  b.preview().openPath(`${FX}/app/index.html`, 3).hover(shot).settle(1.2);
  b.main(shot, "Screenshot → chat disabled: Screenshots are available in the desktop app");
}

// ── Agent writes: html surfaces, md does not ─────────────────────────────────────────────────────────
{
  const b = entry("AGENT-HTML-WRITE", "Agent writes an .html: the page surfaces for the Preview; reading one does nothing", [
    "WORKSPACE-045", "WORKSPACE-047", "APPB-505", "APPB-509",
  ]);
  b.step({ do: "type", target: T.composer, text: "Build a Lucid Agent World mini game: penalty shootout" }).settle(1).key("Enter")
    .waitFor({ role: "button", name: "catch-the-bug" }, 90).settle(1)
    .still("read", { role: "button", name: "catch-the-bug" }, "The agent read an .html file: nothing surfaces for the Preview")
    .waitFor({ role: "button", name: "Preview ready", selector: "#prevCurtain button" }, 120).settle(2);
  b.main({ role: "generic", name: "preview chip", selector: "#prevCurtain" }, "The agent wrote games/penalty-shootout/index.html: Preview ready");
}
{
  const b = entry("AGENT-MD-WRITE", "Agent writes a .md: the Preview stays closed", ["WORKSPACE-046"]);
  b.step({ do: "type", target: T.composer, text: "Write the release notes and changelog" }).settle(1).key("Enter")
    .waitFor({ role: "button", name: "Allow once" }, 120).settle(1.5);
  b.main({ role: "button", name: "2.4.0.md", selector: ".tchip.create, .tchip.write" }, "The agent wrote docs/releases/2.4.0.md: no Preview chip, panel stays closed");
}

writeFileSync(OUT, JSON.stringify({ version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries }, null, 2) + "\n");
console.log(`${entries.length} entries -> ${OUT}`);
