// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generates docs/parity/captures/areas/WORKSPACE.part-B.manifest.json (WsB, rows WORKSPACE-137..231).
import { writeFileSync } from "node:fs";
const OUT = "/home/alex/projects/personal/lucidagentide-wt/parity-captures/docs/parity/captures/areas/WORKSPACE.part-B.manifest.json";
const F = "/home/alex/projects/personal/lucidagentide-wt/parity-captures/docs/parity/captures/areas/WORKSPACE.fixtures/B/"; // absolute: the QA engine resolves the Preview path field on the local disk
const W = (n) => `WORKSPACE-${String(n).padStart(3, "0")}`;
const rows = (...ns) => ns.map(W);
const PROMPT = "Build a Lucid Agent World mini game: penalty shootout";
const LIVE_AGENT = "The scripted agent and the preview curtain run on real timers (agent stream, 0.7 s and 2.2 s paint looks, probe frame); a frame-stepped walk freezes them";
const LIVE_FRAME = "The previewed page and its inspect bridge answer on real timers (bridge pings 400 ms apart, the page's own animation); a frame-stepped walk freezes them";

const t = (role, name, extra = {}) => ({ role, name, ...extra });
const click = (role, name, extra) => ({ do: "click", target: t(role, name, extra) });
const hover = (role, name, extra, at) => ({ do: "hover", target: t(role, name, extra), ...(at ? { at } : {}) });
const settle = (seconds) => ({ do: "settle", seconds });
const key = (keys) => ({ do: "key", keys });
const wait = (role, name, timeout_s = 30, extra, state) => ({ do: "wait_for", target: t(role, name, extra), timeout_s, ...(state ? { state } : {}) });
const type = (role, name, text, extra) => ({ do: "type", target: t(role, name, extra), text });

const PREVIEW = t("button", "Preview", { exact: true });
const MORE = t("button", "More", { exact: true, selector: "#prevMoreBtn" });
const FRAME = t("iframe", "preview", { selector: "#prevStage iframe:not([hidden])" });
const openPreview = () => [{ do: "click", target: PREVIEW }, settle(1.5)];
const openFile = (file) => [type("textbox", "Open a local file", F + file), click("button", "Open", { exact: true }), settle(2.5)];
const clearPath = () => [click("textbox", "Open a local file"), key("Control+a"), key("Backspace")];
const capture = () => [{ do: "click", target: MORE }, settle(0.8), click("menuitem", "Capture frames"), settle(0.3)];
const sendMain = () => [type("textbox", "Message the agent", PROMPT), key("Enter")];
const READY = "Open the preview of Penalty Shootout";
const spawnLane = () => [
  click("button", "LUCID Fleet - hub and agents"),
  wait("dialog", "LUCID Fleet - local and remote agents", 10),
  click("button", "Agent", { exact: true }), settle(1.5),
  click("button", "Spawn"),
  wait("textbox", "Prompt this agent", 60), settle(2),
];
const promptLane = (text) => [type("textbox", "Prompt this agent", text), key("Enter")];
const toast = (title) => t("heading", title);

const E = [];
const add = (e) => { E.push(e); return e; };
const at = (steps) => steps.length - 1; // index of the last step pushed

// ── Composer preview chip (curtain) ───────────────────────────────────────────────────────────────
{
  const s = [...sendMain()];
  s.push(wait("button", "Preparing a preview of index.html", 45)); const iLoad = at(s);
  s.push(wait("button", READY, 40), settle(1)); const iReady = at(s);
  s.push(hover("button", READY), settle(1.2)); const iTip = at(s);
  s.push(hover("button", "Dismiss these previews"), settle(1.2)); const iX = at(s);
  s.push(click("button", READY), settle(2.5));
  add({
    id: "WORKSPACE-B-CHIP-MAIN",
    rows: rows(176, 140, 184, 185, 187, 189, 188).concat(["APPB-505","APPB-509","APPB-511","APPB-512","APPB-513","APPA-164","APPC-022"]),
    title: "Composer preview chip: preparing, ready with thumbnail, tooltip, Not now x, click opens the Preview",
    steps: s,
    stills: [
      { after_step: iLoad, name: "loading", annotate: { target: t("button", "Preparing a preview of index.html"), caption: "Chip \"Preparing preview\" with the file name while the page loads out of sight" } },
      { after_step: iReady, name: "ready", annotate: { target: t("button", READY), caption: "Page rendered: chip turns \"Preview ready\" with title and canvas thumbnail" } },
      { after_step: iTip, name: "tooltip", annotate: { target: t("button", READY), caption: "Hover: tooltip \"Open the preview\"" } },
      { after_step: iX, name: "dismiss-x", annotate: { target: t("button", "Dismiss these previews"), caption: "The x beside the chip: Not now, dismiss these previews" } },
    ],
    still_at: "end",
    annotate: { target: t("button", "Agent", { exact: true }), caption: "Chip click opens the Preview on the Agent tab; the chip is hidden while it is open" },
    live: LIVE_AGENT,
  });
}
{
  const s = [...sendMain(), wait("button", READY, 60), settle(1), click("button", "Dismiss these previews"), settle(2)];
  add({
    id: "WORKSPACE-B-CHIP-DISMISS",
    rows: rows(188).concat(["APPB-513"]),
    title: "Not now x dismisses the composer preview invitation",
    steps: s,
    still_at: "end",
    annotate: { box: [1040, 48, 300, 70], caption: "After Not now the invitation is gone; the page waits on its Preview tab" },
    live: LIVE_AGENT,
  });
}
// ── Fleet lane chip, +N badge, lane tab in the Preview strip ──────────────────────────────────────
{
  const s = [...spawnLane(), ...promptLane(PROMPT)];
  s.push(wait("button", READY, 60, { nth: 1 }), settle(1.5)); const iLane = at(s);
  s.push(hover("button", READY, { nth: 1 }), settle(1)); const iHover = at(s);
  s.push(click("button", "Hide this preview chip"), settle(1.2));
  add({
    id: "WORKSPACE-B-CHIP-LANE",
    rows: rows(192, 194),
    title: "Fleet lane card shows its own compact preview chip; its x hides it with an Undo toast",
    steps: s,
    stills: [
      { after_step: iLane, name: "lane-chip", annotate: { target: t("button", READY, { nth: 1 }), caption: "The lane's own compact preview chip in its transcript corner" } },
      { after_step: iHover, name: "hover-x", annotate: { target: t("button", "Hide this preview chip"), caption: "Hover shows the red x that hides this lane's chip" } },
    ],
    still_at: "end",
    annotate: { target: toast("Preview chip hidden"), caption: "Toast \"Preview chip hidden\" with Undo" },
    live: LIVE_AGENT,
  });
}
{
  const s = [...sendMain(), wait("button", READY, 60), settle(1), ...spawnLane(), ...promptLane(PROMPT)];
  s.push(wait("button", "1 more waiting", 70), settle(1.5)); const iMore = at(s);
  s.push({ do: "click", target: PREVIEW }, settle(2)); const iTabs = at(s);
  s.push(hover("button", "sample-platform", { selector: "#prevTabs .prev-tab-lane" }), settle(1.2)); const iTabTip = at(s);
  s.push(hover("button", "Close this agent's preview tab"), settle(1.2));
  add({
    id: "WORKSPACE-B-CHIP-MORE",
    rows: rows(186, 199, 204, 205).concat(["APPC-023","APPC-024","APPA-368","APPA-473","APPD-184"]),
    title: "Two pending pages: composer chip +1 badge, lane tab added to the Preview strip with kind icon and close x",
    steps: s,
    stills: [
      { after_step: iMore, name: "plus-one", annotate: { target: t("button", "1 more waiting"), caption: "Composer chip \"+1\": one more preview invitation waits behind the newest" } },
      { after_step: iTabs, name: "lane-tab", annotate: { target: t("button", "sample-platform", { selector: "#prevTabs .prev-tab-lane" }), caption: "The lane's page got its own tab, named by the lane, with a page icon" } },
      { after_step: iTabTip, name: "tab-tip", annotate: { target: t("button", "sample-platform", { selector: "#prevTabs .prev-tab-lane" }), caption: "Lane tab tooltip names the path and its kind" } },
    ],
    still_at: "end",
    annotate: { target: t("button", "Close this agent's preview tab"), caption: "Close x on the lane tab: \"Close this agent's preview tab\"" },
    live: LIVE_AGENT,
  });
}
{
  const s = [...spawnLane(), ...promptLane(PROMPT), wait("button", READY, 60, { nth: 1 }), settle(1),
    { do: "click", target: t("button", "More", { exact: true }) }, settle(1.2), click("menuitem", "Orbit view"), settle(3)];
  add({
    id: "WORKSPACE-B-CHIP-ORBIT",
    rows: rows(193),
    title: "Fleet Orbit: the lane's spoke carries its compact preview chip",
    steps: s,
    still_at: "end",
    annotate: { target: t("button", READY, { nth: 1 }), caption: "Orbit spoke shows the lane's compact preview chip" },
    live: LIVE_AGENT,
  });
}
{
  const s = [...spawnLane(), ...promptLane("Threat-model the file upload path and fix findings"), settle(30),
    { do: "click", target: PREVIEW }, settle(2)];
  add({
    id: "WORKSPACE-B-LANE-MD-NOTAB",
    rows: rows(201),
    title: "A lane that writes only a markdown note gets no preview chip and no Preview tab",
    steps: s,
    still_at: "end",
    annotate: { target: t("button", "Yours", { exact: true, selector: "#prevTabs" }), caption: "Lane wrote file-upload.md: no chip, and the strip holds only Yours and Agent" },
    live: LIVE_AGENT,
  });
}
// ── Agent Worlds (Visualize) chip, hover card, fly-out ────────────────────────────────────────────
{
  const s = [...sendMain(), wait("button", READY, 60), settle(1),
    click("button", "Visualize agents and token flow"), wait("dialog", "Visualize: agents, subagents and token flow", 15),
    click("checkbox", "Auto camera"), settle(2.5)];
  const iChip = at(s);
  s.push(hover("button", READY, { nth: 1 }), settle(1)); const iCard = at(s);
  s.push(key("Escape"), settle(0.8)); const iEsc = at(s);
  s.push(click("button", READY, { nth: 1 }), settle(2)); const iOpen = at(s);
  s.push(click("button", "Close", { exact: true, selector: "#prevClose" }), settle(1.5));
  add({
    id: "WORKSPACE-B-CHIP-WORLDS",
    rows: rows(195, 196, 197, 187, 191).concat(["APPB-482","APPB-501","APPD-176"]),
    title: "Agent Worlds: preview chip above the Main node, hover card, Esc, fly-out over Visualize and slide back",
    steps: s,
    stills: [
      { after_step: iChip, name: "chip", annotate: { target: t("button", READY, { nth: 1 }), caption: "Preview chip floats above the Main hub node in Visualize" } },
      { after_step: iCard, name: "card", annotate: { target: t("button", "Open preview"), caption: "Hover card: title, path, Open preview" } },
      { after_step: iEsc, name: "esc", annotate: { target: t("button", READY, { nth: 1 }), caption: "Esc hides the card; focus stays on the chip" } },
      { after_step: iOpen, name: "open", annotate: { target: t("button", "Agent", { exact: true }), caption: "Click: the Preview flies out over Visualize on the Agent tab" } },
    ],
    still_at: "end",
    annotate: { target: t("button", READY, { nth: 1 }), caption: "Closed: the panel slid back into the chip; Visualize stays open" },
    live: LIVE_AGENT,
  });
}
// ── New chat keeps Yours, drops the agent tab ────────────────────────────────────────────────────
{
  const s = [...openPreview(), ...openFile("pick.html"), ...sendMain(), wait("button", "new update", 60), settle(1.5)];
  const iBefore = at(s);
  s.push(click("button", "New session"), settle(2.5), click("button", "Agent", { exact: true }), settle(1.2)); const iAgent = at(s);
  s.push(click("button", "Yours", { exact: true }), settle(1.5));
  add({
    id: "WORKSPACE-B-NEWCHAT-PREVIEW",
    rows: rows(198).concat(["APPA-164","APPC-021","APPC-022","APPB-499","APPC-014"]),
    title: "New chat drops the agent's preview tab but keeps the user's own Yours tab",
    steps: s,
    stills: [
      { after_step: iBefore, name: "before", annotate: { target: t("button", "new update"), caption: "Before: Yours shows the user's page, the Agent tab has the agent's page" } },
      { after_step: iAgent, name: "agent-empty", annotate: { target: t("button", "Agent", { exact: true }), caption: "After New session the Agent tab is empty" } },
    ],
    still_at: "end",
    annotate: { target: t("button", "Yours", { exact: true }), caption: "The Yours tab still shows the user's page" },
    live: LIVE_AGENT,
  });
}
// ── Pick element ─────────────────────────────────────────────────────────────────────────────────
add({
  id: "WORKSPACE-B-PICK-EMPTY", rows: rows(158, 216).concat(["APPA-154"]),
  title: "Pick with nothing open: toast Nothing to pick from",
  steps: [...openPreview(), click("button", "Pick element"), settle(1)],
  still_at: "end", annotate: { target: toast("Nothing to pick from"), caption: "Pick on an empty tab: \"Nothing to pick from\"" }, live: LIVE_FRAME,
});
add({
  id: "WORKSPACE-B-PICK-IMAGE", rows: rows(159, 217),
  title: "Pick on an image: toast This page cannot be picked",
  steps: [...openPreview(), ...openFile("photo.png"), click("button", "Pick element"), settle(2.5)],
  still_at: "end", annotate: { target: toast("This page cannot be picked"), caption: "Pick on an image: \"This page cannot be picked\"" }, live: LIVE_FRAME,
});
{
  const s = [...openPreview(), ...openFile("pick.html"), click("button", "Pick element"), settle(1)]; const iArm = at(s);
  s.push(hover("iframe", "preview", { selector: "#prevStage iframe:not([hidden])" }, { x: 0.5, y: 0.3 }), settle(0.8)); const iHover = at(s);
  s.push(key("ArrowLeft"), settle(0.6)); const iParent = at(s);
  s.push(key("Enter"), settle(1.2)); const iCard = at(s);
  s.push(type("textbox", "Note for the agent (optional)", "Make the price bold"), settle(0.5)); const iNote = at(s);
  s.push(key("Tab"), key("Tab"), key("Tab"), key("Tab"), settle(0.5)); const iTab = at(s);
  s.push(click("button", "Attach to chat"), settle(1.2));
  add({
    id: "WORKSPACE-B-PICK-MODE",
    rows: rows(151, 212, 154, 214, 153, 156, 215, 160, 219, 162, 168, 169, 220, 171, 164, 165, 221).concat(["APPA-154","APPD-193"]),
    title: "Pick element: armed, hover highlight, arrow keys, picked-element card, note, Tab trap, Attach to chat",
    steps: s,
    stills: [
      { after_step: iArm, name: "armed", annotate: { target: t("button", "Pick element"), caption: "Pick on: button pressed, hint \"Click an element to pick it...\"" } },
      { after_step: iHover, name: "hover", annotate: { target: FRAME, caption: "Hover highlight box with its \"tag.class W x H\" label" } },
      { after_step: iParent, name: "arrow", annotate: { target: FRAME, caption: "ArrowLeft moves the highlight to the parent element" } },
      { after_step: iCard, name: "card", annotate: { target: t("dialog", "Picked element"), caption: "Enter picks: card with selector, no-screenshot reason, note, Cancel, Attach" } },
      { after_step: iNote, name: "note", annotate: { target: t("textbox", "Note for the agent (optional)"), caption: "Note field \"Note for the agent (optional)\"" } },
      { after_step: iTab, name: "tab-cycle", annotate: { target: t("dialog", "Picked element"), caption: "Tab cycles note, Cancel, Attach and back inside the card" } },
    ],
    still_at: "end",
    annotate: { target: toast("Element added to the composer"), caption: "Attach: picked element on the composer tray, toast; Pick stays on" },
    live: LIVE_FRAME,
  });
}
{
  const s = [...openPreview(), ...openFile("pick.html"), click("button", "Pick element"), settle(1),
    click("iframe", "preview", { selector: "#prevStage iframe:not([hidden])" }, ), settle(1.2)];
  s[s.length - 2].at = { x: 0.5, y: 0.3 };
  const iCard = at(s);
  s.push(click("button", "Cancel", { exact: true }), settle(0.8)); const iCancel = at(s);
  s.push({ do: "click", target: FRAME, at: { x: 0.82, y: 0.3 } }, settle(1.2)); const iNon = at(s);
  s.push(key("Escape"), settle(0.8)); const iEsc1 = at(s);
  s.push(key("Escape"), settle(0.8));
  add({
    id: "WORKSPACE-B-PICK-CLICK",
    rows: rows(155, 160, 163, 171, 161, 168, 157, 215),
    title: "Pick by click (page's own click swallowed), Cancel, non-unique selector title, Esc closes card then stops",
    steps: s,
    stills: [
      { after_step: iCard, name: "clicked", annotate: { target: t("dialog", "Picked element"), caption: "A click picks: the page's own handler did not run (counter stays 0)" } },
      { after_step: iCancel, name: "cancel", annotate: { target: t("button", "Pick element"), caption: "Cancel closes the card; focus returns to Pick" } },
      { after_step: iNon, name: "not-unique", annotate: { target: t("dialog", "Picked element"), caption: "data-testid selector not confirmed unique: title says so" } },
      { after_step: iEsc1, name: "esc-card", annotate: { target: t("button", "Pick element"), caption: "First Esc closes the card; Pick stays on" } },
    ],
    still_at: "end",
    annotate: { target: t("button", "Pick element"), caption: "Second Esc stops Pick: button released, hint gone" },
    live: LIVE_FRAME,
  });
}
{
  const s = [...openPreview(), ...openFile("pick.html"), key("Control+Shift+C"), settle(1)]; const iOn = at(s);
  s.push({ do: "click", target: FRAME, at: { x: 0.1, y: 0.93 } }, settle(1));
  add({
    id: "WORKSPACE-B-PICK-SHORTCUT",
    rows: rows(152, 213, 166, 218),
    title: "Ctrl+Shift+C toggles Pick; an element that cannot describe itself gives a toast",
    steps: s,
    stills: [{ after_step: iOn, name: "shortcut", annotate: { target: t("button", "Pick element"), caption: "Ctrl+Shift+C turned Pick on" } }],
    still_at: "end",
    annotate: { target: toast("That element could not be read"), caption: "Element whose box cannot be read: \"That element could not be read\"" },
    live: LIVE_FRAME,
  });
}
{
  const s = [...openPreview(), ...openFile("pick.html"), click("button", "Pick element"), settle(1),
    click("button", "Reload", { exact: true }), settle(2.5),
    hover("iframe", "preview", { selector: "#prevStage iframe:not([hidden])" }, { x: 0.5, y: 0.3 }), settle(0.8)];
  const iReload = at(s);
  s.push(click("button", "Close", { exact: true, selector: "#prevClose" }), settle(1), { do: "click", target: PREVIEW }, settle(2));
  add({
    id: "WORKSPACE-B-PICK-STOPS",
    rows: rows(170, 222).concat(["APPA-151","APPA-157","APPD-179","APPD-176"]),
    title: "Pick re-arms after a reload and stops when the Preview panel closes",
    steps: s,
    stills: [{ after_step: iReload, name: "reloaded", annotate: { target: FRAME, caption: "After Reload, Pick is armed again: the hover still highlights" } }],
    still_at: "end",
    annotate: { target: t("button", "Pick element"), caption: "Closing the panel stopped Pick: reopened, the button is off" },
    live: LIVE_FRAME,
  });
}
// ── Capture frames ───────────────────────────────────────────────────────────────────────────────
add({
  id: "WORKSPACE-B-CAP-EMPTY", rows: rows(144).concat(["APPC-048","APPD-191"]),
  title: "Capture frames with no page open",
  steps: [...openPreview(), ...capture(), settle(1)],
  still_at: "end", annotate: { target: toast("Capture"), caption: "Capture with an empty tab: \"Open a local page in this agent first.\"" }, live: LIVE_FRAME,
});
{
  const s = [...openPreview(), ...openFile("driven.html"), settle(1), ...capture(), wait("heading", "Capture recorded", 30), settle(0.8)];
  const iFirst = at(s);
  s.push(click("button", "Dismiss notification"), settle(0.5), ...capture(), wait("heading", "Capture matches its baseline", 40), settle(0.8));
  add({
    id: "WORKSPACE-B-CAP-DRIVEN",
    rows: rows(141, 142, 145, 146, 223, 226).concat(["APPA-160","APPC-047","APPC-050","APPC-053","APPD-191"]),
    title: "Capture frames on a driven scene: recorded as baseline, second pass matches it, verdict note in the Preview notice",
    steps: s,
    stills: [{ after_step: iFirst, name: "recorded", annotate: { target: toast("Capture recorded"), caption: "First driven pass: \"Capture recorded\", stored as the baseline; note above the page" } }],
    still_at: "end",
    annotate: { target: toast("Capture matches its baseline"), caption: "Second pass: \"Capture matches its baseline\"" },
    live: LIVE_FRAME,
  });
}
add({
  id: "WORKSPACE-B-CAP-SAMPLED", rows: rows(142, 224, 144).concat(["APPC-051"]),
  title: "Capture frames on a page without lucidRenderAt: sampled only",
  steps: [...openPreview(), ...openFile("sampled.html"), settle(1), ...capture(), wait("heading", "Capture: sampled only", 30), settle(0.8)],
  still_at: "end", annotate: { target: toast("Capture: sampled only"), caption: "No lucidRenderAt: sampled on its own clock, \"Capture: sampled only\"" }, live: LIVE_FRAME,
});
{
  const s = [...openPreview(), ...openFile("random.html"), settle(1), ...capture(), wait("heading", "Capture recorded", 30), settle(0.5),
    click("button", "Dismiss notification"), settle(0.5), ...capture(), wait("heading", "Capture: not reproducible", 40), settle(0.8)];
  add({
    id: "WORKSPACE-B-CAP-RANDOM", rows: rows(144, 145, 226).concat(["APPC-051"]),
    title: "A driven scene that renders differently each pass: second capture is not reproducible",
    steps: s, still_at: "end",
    annotate: { target: toast("Capture: not reproducible"), caption: "Second pass differs from its baseline: \"Capture: not reproducible\"" }, live: LIVE_FRAME,
  });
}
{
  const s = [...openPreview(), ...openFile("nocanvas.html"), ...capture(), wait("heading", "Capture: sampled only", 30), settle(0.8)];
  const iNo = at(s);
  s.push(click("button", "Dismiss notification"), ...clearPath(), ...openFile("bigedge.html"), ...capture(), wait("heading", "Capture: sampled only", 30), settle(0.8)); const iEdge = at(s);
  s.push(click("button", "Dismiss notification"), ...clearPath(), ...openFile("throws.html"), ...capture(), wait("heading", "Capture: sampled only", 30), settle(0.8)); const iThrow = at(s);
  s.push(click("button", "Dismiss notification"), ...clearPath(), ...openFile("heavy.html"), settle(1), ...capture(), wait("heading", "Capture: not reproducible", 60), settle(0.8));
  add({
    id: "WORKSPACE-B-CAP-LIMITS",
    rows: rows(143, 225),
    title: "Capture refusals: no canvas, canvas over 2048 px, scene threw, pass over 64 MB",
    steps: s,
    stills: [
      { after_step: iNo, name: "no-canvas", annotate: { target: toast("Capture: sampled only"), caption: "Bridge error passed verbatim: \"this page has no canvas to capture\"" } },
      { after_step: iEdge, name: "edge", annotate: { target: toast("Capture: sampled only"), caption: "A 3000 px canvas is over the 2048 px capture limit" } },
      { after_step: iThrow, name: "threw", annotate: { target: toast("Capture: sampled only"), caption: "lucidRenderAt threw: the scene error is reported" } },
    ],
    still_at: "end",
    annotate: { target: toast("Capture: not reproducible"), caption: "60 frames of 1.7 MB pass the 64 MB total limit: pass refused" },
    live: LIVE_FRAME,
  });
}
add({
  id: "WORKSPACE-B-CAP-DEAF", rows: rows(227).concat(["APPC-049"]),
  title: "Capture on a page whose bridge never answers",
  steps: [...openPreview(), ...openFile("deaf.html"), ...capture(), wait("heading", "Capture", 30, { exact: true }), settle(0.8)],
  still_at: "end", annotate: { target: toast("Capture"), caption: "Bridge silent: \"This preview is not answering yet...\"" }, live: LIVE_FRAME,
});
// ── Zoom, Fit and wide documents ─────────────────────────────────────────────────────────────────
{
  const s = [...openPreview(), ...openFile("wide.html"), settle(1)]; const iFit = at(s);
  s.push(click("button", "Zoom Preview in"), settle(0.6), click("button", "Zoom Preview in"), settle(1)); const iIn = at(s);
  s.push(click("button", "Reset Preview zoom to 100 percent"), settle(1.2)); const iReset = at(s);
  s.push(...clearPath(), ...openFile("wide.svg"), click("button", "Fit the page in the Preview"), settle(1.5));
  add({
    id: "WORKSPACE-B-ZOOM-WIDE",
    rows: rows(149, 207, 208, 209, 150).concat(["APPA-170","APPA-171","APPA-172","APPA-173","APPB-537","APPB-538","APPB-539","APPB-540","APPB-541","APPC-005","APPD-189","APPA-165","APPA-166","APPD-178"]),
    title: "Wide 1920 px page: Fit shows it whole, zoom steps turn Fit off, 100% pans; a wide SVG fits too",
    steps: s,
    stills: [
      { after_step: iFit, name: "fit", annotate: { target: t("button", "Fit the page in the Preview"), caption: "Fit (on): the 1920 x 1080 page is zoomed to show it whole" } },
      { after_step: iIn, name: "zoom-in", annotate: { target: t("button", "Reset Preview zoom to 100 percent"), caption: "+ steps zoom in whole 10% steps and turn Fit off" } },
      { after_step: iReset, name: "pan", annotate: { target: FRAME, caption: "100%: the frame is as big as the page and the panel pans across it" } },
    ],
    still_at: "end",
    annotate: { target: FRAME, caption: "A wide SVG reports its size the same way: Fit shows it whole" },
    live: LIVE_FRAME,
  });
}
// ── Path field accepts quotes and padding ────────────────────────────────────────────────────────
add({
  id: "WORKSPACE-B-PATH-QUOTED", rows: rows(206),
  title: "Preview path field accepts a quoted, padded path",
  steps: [...openPreview(), type("textbox", "Open a local file", `  "${F}pick.html"  `), click("button", "Open", { exact: true }), settle(2.5)],
  still_at: "end",
  annotate: { target: FRAME, caption: "A path pasted with quotes and spaces still opens the page" },
  live: LIVE_FRAME,
});
// ── Carried over from the first wave, extended ───────────────────────────────────────────────────
{
  const s = [...openPreview(), { do: "click", target: MORE }, settle(1.5)]; const iMenu = at(s);
  s.push(click("menuitemcheckbox", "Wheel zoom"), settle(0.8), { do: "click", target: MORE }, settle(1.2));
  add({
    id: "WORKSPACE-PREVIEW-MORE",
    rows: rows(141, 148, 211).concat(["APPA-156","APPA-158","APPA-159","APPA-160","APPA-162","APPA-163","APPB-494","APPB-542","APPD-188"]),
    title: "Preview More menu: browse, markup, capture, phone, games, wheel zoom",
    steps: s,
    stills: [{ after_step: iMenu, name: "menu", annotate: { target: t("menuitem", "Capture frames"), caption: "Preview More menu lists Capture frames and Wheel zoom" } }],
    still_at: "end",
    annotate: { target: t("menuitemcheckbox", "Wheel zoom"), caption: "Wheel zoom toggled on: plain wheel now zooms local documents" },
    live: LIVE_FRAME,
  });
}
// ── Settings: Lucid may look at a picture of the screen ─────────────────────────────────────────
add({
  id: "WORKSPACE-B-LUCID-PICTURE", rows: rows(231),
  title: "Mini Lucid card: Lucid may look at a picture of the screen (default on)",
  steps: [click("button", "Settings", { exact: true }), settle(1.2), type("searchbox", "Search settings", "Mini Lucid"), settle(0.8), key("Enter"), settle(1.5),
    { do: "scroll", target: t("checkbox", "Lucid may look at a picture of the screen") }, settle(0.8)],
  still_at: "end",
  annotate: { target: t("checkbox", "Lucid may look at a picture of the screen"), caption: "Setting \"Lucid may look at a picture of the screen\", on by default" },
});

const m = { version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries: E };
writeFileSync(OUT, JSON.stringify(m, null, 2) + "\n");
console.log(`${E.length} entries -> ${OUT}`);
