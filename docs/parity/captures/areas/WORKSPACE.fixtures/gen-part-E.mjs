// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generator for docs/parity/captures/areas/WORKSPACE.part-E.manifest.json (WsE: sessions sidebar rows 492-636).
// node gen-E.mjs > out.json
const T = (role, name, extra = {}) => ({ role, name, ...extra });
const MSG = T("textbox", "Message the agent");
const STOP = T("button", "Stop", { exact: true });
const SIDE_TOGGLE = T("button", "Sessions panel");
const COLLAPSE = T("button", "Collapse panel");
const NEWS = T("button", "New session", { exact: true });
const NEWS_TOAST = T("button", "New session", { exact: true, nth: 1 });
const SEARCH = T("searchbox", "Search sessions by title or by what was said");
const HISTORY = T("button", "Export or import session history");
const LIST = T("list", "Sessions list", { selector: "#sessList" });
const TOAST = T("alert", "notification", { selector: "#toasts .toast" });
const ROW = (n) => T("button", "session row", { selector: `#sessList > .sess:nth-of-type(${n})` });
const FLEET = T("button", "LUCID Fleet - hub and agents");
const LANE_IN = T("textbox", "Prompt this agent", { selector: "[data-fleet-input]", nth: 0 });

const settle = (seconds) => ({ do: "settle", seconds });
const click = (target, extra = {}) => ({ do: "click", target, ...extra });
const hover = (target) => ({ do: "hover", target });
const type = (target, text) => ({ do: "type", target, text });
const key = (keys) => ({ do: "key", keys });
const waitFor = (target, state, timeout_s) => ({ do: "wait_for", target, state, timeout_s });

// Prompts that pick the scripted agent's say-only scripts (about a second each, no approval ask).
const Q1 = "Draft the commit message for these staged changes in the login form";
const Q2 = "Explain like you are talking to a 5th grader what the health check does";
const RELEASE = "Write the release notes and changelog"; // tool-using script with thinking and one exec ask

/** A quick turn in the main composer; returns when the Stop button is gone. */
const quick = (text) => [type(MSG, text), key("Enter"), { ...waitFor(STOP, "visible", 15), optional: true }, waitFor(STOP, "gone", 60), settle(1)];
/** The release-notes turn: thinking, tools, one exec ask answered with `answer` ("Allow once" or "Block"). */
const release = (answer) => [type(MSG, RELEASE), key("Enter"), waitFor(T("button", "Allow once"), "visible", 150), settle(1),
  click(T("button", answer, answer === "Block" ? { exact: true } : {})), waitFor(STOP, "gone", 120), settle(2)];
/** The first send of a page load collapses the sidebar once (APPA-013); this reopens it. */
const reopen = () => [click(SIDE_TOGGLE), settle(1)];
/** Sidebar open whatever the profile remembered: force-collapse (skipped when hidden), then toggle open. */
const ensureOpen = () => [click(COLLAPSE, { optional: true }), settle(0.8), click(SIDE_TOGGLE), settle(1.2)];
/** New session from the sidebar header when the thread has content: the "Start a new session?" toast confirms. */
const newSess = () => [click(NEWS), settle(1), click(NEWS_TOAST), settle(1.5)];
/** Re-read the session list now (a query then Esc repaints it), instead of waiting for the 15 s poll. */
const refresh = () => [type(SEARCH, "x"), settle(0.6), key("Escape"), settle(1.5)];
const twoQuick = () => [...quick(Q1), ...reopen(), ...newSess(), ...quick(Q2), settle(1)];
const spawnLane = (prompt) => [click(FLEET), settle(2), click(T("button", "Agent", { exact: true, selector: "[data-fleet-add]" })), settle(1),
  click(T("button", "Spawn", { selector: "[data-spawn-go]" })), waitFor(LANE_IN, "visible", 90), settle(2), type(LANE_IN, prompt), key("Enter")];

/** Build an entry: `walk` is a list of steps and markers { still: name, annotate } placed after the step before it. */
function entry(id, title, rows, walk, main, extra = {}) {
  const steps = [];
  const stills = [];
  let mainAt = "end";
  for (const w of walk) {
    if (w.still) {
      if (w.still === "MAIN") mainAt = steps.length - 1;
      else stills.push({ after_step: steps.length - 1, name: w.still, annotate: w.annotate });
      continue;
    }
    steps.push(w);
  }
  return { id, rows, title, ...extra, steps, ...(stills.length ? { stills } : {}), still_at: mainAt, annotate: main };
}
const shot = (name, target, caption) => ({ still: name, annotate: target.length === 4 && Array.isArray(target) ? { box: target, caption } : { target, caption } });
const LIVE = "agent turns and toasts run on page timers and the engine in real time";

const W = (...n) => n.map((x) => (typeof x === "number" ? `WORKSPACE-${x}` : x));
const entries = [];

// 1. Sidebar chrome on a fresh workspace: empty state, header buttons and their tips, collapse remembered.
entries.push(entry("WORKSPACE-SIDEBAR", "Sidebar: workspace bar, Sessions header, search, empty state; collapse is remembered",
  W(492, 503, 602, 584, 366, 367, "APPA-057", "APPA-058", "APPA-059", "APPA-060", "APPA-078", "APPD-642"), [
    ...ensureOpen(), settle(0.5),
    { still: "MAIN" },
    hover(HISTORY), settle(1.2),
    shot("history-tip", HISTORY, "History button tip: export or import this project's sessions, offline"),
    hover(NEWS), settle(1.2),
    shot("new-tip", NEWS, "New session button in the Sessions header"),
    click(COLLAPSE), settle(1.2),
    shot("collapsed", SIDE_TOGGLE, "Collapse panel hides the Sessions sidebar; the rail button brings it back"),
    { do: "navigate", to: "/" }, settle(4),
    shot("collapsed-after-reload", SIDE_TOGGLE, "After a reload the sidebar stays collapsed (remembered)"),
    ...reopen(),
  ], { target: T("note", "No sessions yet", { selector: "#sessList .side-empty" }), caption: "Sessions sidebar: workspace bar, header buttons, search, empty state" }));

// 2. Session rows after two chats, the new-session confirm, the row tip.
entries.push(entry("WORKSPACE-SESSION-ROW", "Two saved sessions: rows with title, model, turns, time; active row; row tip and buttons",
  W(492, 493, 494, 495, 500, 505, 536, 561, 584, "APPA-013", "APPA-328", "APPA-065", "APPA-071", "APPA-073", "APPD-512", "APPD-517", "APPD-519"), [
    ...quick(Q1),
    shot("collapsed-on-send", SIDE_TOGGLE, "The first message collapses the Sessions panel once; the rail reopens it"),
    ...reopen(),
    click(NEWS), settle(1),
    shot("new-confirm", TOAST, "New session with a conversation on screen asks first; it stays in history"),
    click(NEWS_TOAST), settle(1.5), ...quick(Q2), settle(1),
    { still: "MAIN" },
    hover(ROW(2)), settle(1.5),
    shot("row-tip", ROW(2), "Row tip: title, model, turns and time; Archive and Delete appear on hover"),
  ], { target: LIST, caption: "Rows: first message as title, model, turn count, relative time; newest active" }, { live: LIVE }));

// 3. Opening a saved session: transcript plus restored thinking and tool steps.
entries.push(entry("WORKSPACE-SESS-OPEN", "Click a saved session: transcript and restored thinking and steps; the last click wins",
  W(568, 500, 590, 591, 593, 594, 582, "APPA-074", "APPD-507"), [
    ...release("Allow once"), ...reopen(), ...newSess(), ...quick(Q2),
    click(ROW(2)), settle(3),
    { still: "MAIN" },
    click(T("button", "Thinking · restored")), settle(1.2),
    shot("thinking-open", T("button", "Thinking · restored"), "Restored thinking block opens on click"),
    click(T("button", "steps · restored")), settle(1.2),
    shot("steps-open", T("button", "steps · restored"), "Restored tool-steps window lists each step of that turn"),
    click(ROW(1)), click(ROW(2)), settle(3),
    shot("last-click-wins", ROW(2), "Two quick clicks: the session clicked last is the one that opens"),
  ], { target: T("button", "Thinking · restored"), caption: "Opened session: transcript with restored thinking and tool steps under its prompt" }, { live: LIVE }));

// 4. A restored turn whose exec ask was blocked: the failed row.
entries.push(entry("WORKSPACE-SESS-FAILED", "A reopened session whose turn had a blocked tool call shows the failed row",
  W(591, 592), [
    ...release("Block"), ...reopen(), ...newSess(), ...quick(Q2),
    click(ROW(2)), settle(3),
    click(T("button", "failed · restored")), settle(1.5),
  ], { target: T("button", "failed · restored"), caption: "Restored steps window: N steps · 1 failed, with Tool Call Actions · failed rows" }, { live: LIVE }));

// 5. Search: hits with snippet and marks, empty state, Esc, opening a hit.
entries.push(entry("WORKSPACE-SESSION-SEARCH", "Session search: hit with snippet and marks, no-match state, Esc clears, a hit opens",
  W(517, 518, 521, 522, 523, 526, 528, 530, "APPA-061", "APPA-070", "APPA-076", "APPA-077", "APPD-509"), [
    ...twoQuick(),
    type(SEARCH, "trimmed name"), settle(2),
    { still: "MAIN" },
    key("Control+a"), type(SEARCH, "zzqq nothing"), settle(2),
    shot("no-match", T("note", "No sessions match", { selector: "#sessList .side-empty" }), "A query with no hit says so"),
    key("Escape"), settle(1.5),
    shot("esc-cleared", LIST, "Esc clears the box and the normal list returns"),
    type(SEARCH, "trimmed name"), settle(2), click(T("button", "search hit", { selector: "#sessList > .sess" })), settle(3),
    shot("hit-opened", T("button", "search hit", { selector: "#sessList > .sess" }), "Clicking a hit opens that session"),
  ], { target: LIST, caption: "Search by what was said: match count, snippet with the words marked" }, { live: LIVE }));

// 6. New session button: immediate on an empty thread, confirm with an unsent draft.
entries.push(entry("WORKSPACE-NEW-SESSION", "New session: starts at once on an empty thread, asks when a draft would be lost",
  W(584, "APPD-517", "APPD-518"), [
    ...ensureOpen(), click(NEWS), settle(1.5),
    shot("empty-immediate", T("textbox", "Message the agent"), "Empty thread: New session starts a fresh chat with no question"),
    type(MSG, "an unsent idea"), click(NEWS), settle(1.2),
    { still: "MAIN" },
    click(T("button", "Cancel", { exact: true })), settle(1),
  ], { target: TOAST, caption: "With an unsent draft New session asks first: New session or Cancel" }));

// 7. Switch sheet while Main works, live badges, open as an agent, adopt Main's turn, stop and start new.
const SHEET = T("alertdialog", "The main session is still working");
entries.push(entry("WORKSPACE-SWITCH-SHEET", "Main is working: badge, switch sheet, Esc, delete refused, open as an agent, adopt, stop",
  W(535, 562, 572, 573, 575, 576, 578, 579, 584, "APPA-066", "APPC-202", "APPC-203", "APPC-204", "APPC-205", "APPC-207", "APPD-516"), [
    ...quick(Q1), ...reopen(), ...newSess(),
    type(MSG, RELEASE), key("Enter"), waitFor(T("button", "Allow once"), "visible", 150), settle(1), ...refresh(),
    shot("working-badge", T("status", "live badge", { selector: "#sessList .sess-live" }), "Main's session row says working in Main"),
    click(ROW(2)), settle(1.5),
    { still: "MAIN" },
    key("Escape"), settle(1),
    shot("esc-closed", MSG, "Esc (or Stay here) closes the sheet; nothing changed"),
    click(NEWS), settle(1.5),
    shot("new-variant", SHEET, "New session while Main works: start it as an agent, stop and start new, stay"),
    click(T("button", "Stay here")), settle(1),
    hover(ROW(2)), settle(0.5), click(T("button", "Delete session", { nth: 1 })), settle(1),
    shot("delete-refused", TOAST, "Delete while a turn runs: Finish the current turn first"),
    click(ROW(2)), settle(1.5), click(T("button", "Open as an agent")), settle(6), ...refresh(),
    shot("opened-as-agent", T("status", "live badge", { selector: "#sessList .sess:nth-of-type(2) .sess-live" }), "Open as an agent: the session runs in its own agent, badged on its row"),
    click(ROW(1)), settle(3),
    shot("adopt-main", T("button", "Allow once"), "Clicking Main's working row adopts its live turn, approval still pending"),
    click(ROW(2)), settle(3),
    shot("attach-agent", ROW(2), "Clicking the agent's row attaches the composer to that agent"),
    click(NEWS), settle(1.5), click(T("button", "Stop it and start new")), settle(3),
    shot("stopped-new", T("textbox", "Message the agent"), "Stop it and start new: Main's turn is stopped and a fresh chat opens"),
  ], { target: SHEET, caption: "Switch sheet: open as an agent, stop it and switch, or stay here" }, { live: LIVE }));

// 8. Agents toggle: hidden count, tip, shown rows with the agent badge, attach, agent line after dismiss.
const SPOKES_ON = T("button", "Show agent sessions");
const SPOKES_OFF = T("button", "Hide agent sessions");
entries.push(entry("WORKSPACE-AGENTS-TOGGLE", "Agents toggle: hidden count and tip, agent rows with badges, agent line once dismissed",
  W(525, 531, 532, 534, 535, 573, 583, "APPA-062", "APPA-066", "APPA-067", "APPA-199"), [
    ...quick(Q1), ...reopen(), ...spawnLane(Q2), waitFor(T("button", "Copy this reply"), "visible", 90), settle(2), ...refresh(),
    shot("hidden-count", SPOKES_ON, "Agent sessions are hidden by default; the toggle counts them"),
    hover(SPOKES_ON), settle(1.2),
    shot("hidden-tip", SPOKES_ON, "Tip: N sessions your fleet agents ran are hidden"),
    type(SEARCH, "5th grader"), settle(2),
    shot("search-hidden-hint", T("note", "more in agent sessions", { selector: "#sessList .side-empty" }), "Search: N more in agent sessions; turn on Agents to see them"),
    key("Escape"), settle(1.5),
    click(SPOKES_ON), settle(2),
    { still: "MAIN" },
    click(ROW(1)), settle(3),
    shot("attached", ROW(1), "Clicking a row an agent holds attaches the composer to that agent"),
    click(T("button", "Stop this agent")), settle(3),
    click(ROW(1)), settle(3),
    shot("main-took-it", ROW(1), "The stopped agent's session opened in Main"),
    click(T("button", "Respawn", { exact: true })), settle(2.5),
    shot("respawn-refused", T("button", "Respawn", { exact: true }), "Respawn refused: its session is open in the main composer"),
    click(T("button", "Dismiss this agent")), settle(2.5), ...refresh(),
    shot("agent-line", T("status", "agent line", { selector: "#sessList .sess-live" }), "After the agent is gone its row still names the agent that ran it"),
    click(SPOKES_OFF), settle(1),
  ], { target: T("status", "live badge", { selector: "#sessList .sess-live" }), caption: "Agents shown: the agent's session row with its live badge" }, { live: LIVE }));

// 9. A session an agent holds while it waits on approval: badge, refusal toast, export scope per agent.
entries.push(entry("WORKSPACE-SESS-AGENT-ASK", "Agent waiting on approval: badge, open refused with a toast, export scope lists the agent",
  W(535, 574, 608, "APPA-066"), [
    ...quick(Q1), ...reopen(), ...spawnLane(RELEASE), waitFor(T("button", "Allow", { exact: true }), "visible", 150), settle(1),
    click(SPOKES_ON, { optional: true }), settle(1), ...refresh(),
    shot("needs-approval", T("status", "live badge", { selector: "#sessList .sess-live" }), "Agent row badge: needs your approval"),
    click(ROW(1)), settle(1.5),
    { still: "MAIN" },
    click(HISTORY), settle(1), click(T("menuitem", "Export history")), settle(2), key("ArrowDown"), settle(1),
    shot("export-agent-scope", T("combobox", "Which sessions to export"), "Export scope can pick one agent's sessions"),
    key("Escape"), settle(0.5), click(SPOKES_OFF), settle(1),
  ], { target: TOAST, caption: "This session is running in an agent: it is waiting for approval" }, { live: LIVE }));

// 10. Archive and restore.
const ARCH = (n) => T("button", "Archive session", { nth: n });
const ARCHIVED = T("button", "Archived", { selector: "[data-arch-toggle]" });
entries.push(entry("WORKSPACE-ARCHIVED", "Archive a row, Undo, Archived group rows and Restore, refusal, group with no sessions",
  W(536, 538, 539, 540, 541, 542, 543, 547, "APPA-068", "APPA-071", "APPA-072", "APPA-081", "APPA-082", "APPA-084", "APPA-085", "APPA-086", "APPA-184", "APPA-185", "APPD-503", "APPD-505"), [
    ...twoQuick(),
    click(ARCHIVED), settle(1.5),
    shot("nothing-archived", T("note", "Nothing archived yet", { selector: "#sessList .sess-group-body .side-empty" }), "Archived group, opened with nothing in it"),
    click(ARCHIVED), settle(0.8),
    hover(ROW(2)), settle(0.4), hover(ARCH(1)), settle(1.2),
    shot("archive-tip", ARCH(1), "Archive on a row: moves it to the Archived group, nothing deleted"),
    click(ARCH(1)), settle(1),
    shot("archived-toast", TOAST, "Session archived, with Undo; the Archived count goes up"),
    click(T("button", "Undo", { exact: true })), settle(1.5),
    shot("undo", LIST, "Undo restores it to the list"),
    hover(ROW(2)), settle(0.4), click(ARCH(1)), settle(1.5), click(ARCHIVED), settle(2),
    { still: "MAIN" },
    hover(T("button", "Restore session")), settle(1.2),
    shot("restore-tip", T("button", "Restore session"), "Restore on an archived row: back to the sessions list"),
    click(T("button", "Restore session")), settle(2),
    shot("restored", LIST, "Restored: the row is back in the list and the group count drops"),
    hover(ROW(1)), settle(0.4), click(ARCH(0)), settle(1),
    shot("refused", TOAST, "Couldn't archive: the session is open in Main"),
    ...newSess(), hover(ROW(1)), settle(0.4), click(ARCH(0)), settle(1.5), hover(ROW(1)), settle(0.4), click(ARCH(0)), settle(2),
    shot("only-archived", ARCHIVED, "With every session archived the Archived group still shows"),
  ], { target: ARCHIVED, caption: "Archived group open: archived row with its line and Restore" }, { live: LIVE }));

// 11. Auto-archive rule popover.
const RULE = T("button", "Auto-archive", { selector: "[data-arch-rule]" });
const POP = T("dialog", "Auto-archive rule", { selector: ".arch-pop" });
entries.push(entry("WORKSPACE-SESS-ARCHRULE", "Auto-archive rule: popover, settings, Save, Save and archive now with confirm and result",
  W(548, 549, 550, 551, 552, 553, 554, 555, 556, "APPA-083", "APPA-186", "APPA-187", "APPA-188", "APPA-189", "APPA-190", "APPA-191", "APPA-192", "APPA-193", "APPD-504"), [
    ...quick(Q1), ...reopen(),
    hover(RULE), settle(1.2),
    shot("rule-tip", RULE, "Sliders on the Archived header: the auto-archive rule"),
    click(RULE), settle(1.5),
    { still: "MAIN" },
    click(T("checkbox", "Archive automatically")),
    click(T("spinbutton", "Sessions untouched for", { selector: "[data-ap-days]" })), key("Control+a"), key("1"), key("4"),
    click(T("spinbutton", "Agent and empty sessions after", { selector: "[data-ap-spoke]" })), key("Control+a"), key("3"),
    click(T("button", "Save", { exact: true })), settle(1.5),
    shot("saved", POP, "Save keeps the rule and says how many sessions match it now"),
    click(T("button", "Save and archive now")), settle(1.2),
    shot("archive-now-confirm", TOAST, "Save and archive now asks: Archive N sessions?"),
    click(T("button", "Archive", { exact: true })), settle(1),
    shot("archive-now-result", TOAST, "Result toast: Archived N sessions"),
    click(RULE), settle(1.5),
    shot("last-pass", POP, "The popover now reports the last pass"),
  ], { target: POP, caption: "Auto-archive popover: switch, two ages, rule preview, Save and Archive now" }, { live: LIVE }));

// 12. Delete.
const DEL = (n) => T("button", "Delete session", { nth: n });
entries.push(entry("WORKSPACE-DELETE-CONFIRM", "Delete a session: tip, confirm toast, deleted toast; deleting the open one resets the thread",
  W(561, 563, 565, 566, "APPA-073", "APPC-207", "APPC-208", "APPD-506"), [
    ...twoQuick(),
    hover(ROW(2)), settle(0.4), hover(DEL(1)), settle(1.2),
    shot("delete-tip", DEL(1), "Trash icon on a row: Delete session"),
    click(DEL(1)), settle(1),
    { still: "MAIN" },
    click(T("button", "Delete", { exact: true })), settle(0.7),
    shot("deleted", TOAST, "Session deleted: the row is gone"),
    hover(ROW(1)), settle(0.4), click(DEL(0)), settle(1), click(T("button", "Delete", { exact: true })), settle(1.5),
    shot("open-one-deleted", MSG, "Deleting the open session resets the thread to a fresh chat"),
  ], { target: TOAST, caption: "Delete session? The title is named; it can't be undone; audit records stay" }, { live: LIVE }));

// 13. Knowledge Graph Ingest group.
const INGEST_PROMPT = "Extract DURABLE facts about the USER from their message (preferences, decisions, behaviors). I keep a vegetable garden. Draft the commit message for these staged changes";
const INGEST = T("button", "Knowledge Graph Ingest");
entries.push(entry("WORKSPACE-SESS-INGEST", "Knowledge Graph Ingest group: count, expand, clear tip, confirm, result",
  W(510, 511, 513, 514, 515, "APPA-079", "APPA-080", "APPA-202", "APPA-203", "APPD-502"), [
    ...quick(INGEST_PROMPT), ...reopen(), ...newSess(), ...quick(Q2), settle(1),
    { still: "MAIN" },
    click(INGEST), settle(1.2),
    shot("expanded", INGEST, "The chevron opens the group to show its extraction sessions"),
    hover(T("button", "Clear ingest sessions")), settle(1.2),
    shot("clear-tip", T("button", "Clear ingest sessions"), "Trash on the group: delete all N throwaway extraction sessions"),
    click(T("button", "Clear ingest sessions")), settle(1),
    shot("clear-confirm", TOAST, "Clear ingest sessions? Chats and knowledge graph are not affected"),
    click(T("button", "Clear", { exact: true })), settle(0.8),
    shot("cleared", TOAST, "Cleared N ingest sessions; chats unchanged"),
  ], { target: INGEST, caption: "Extraction sessions grouped apart from chats, with a count, collapsed" }, { live: LIVE }));

// 14. History menu.
entries.push(entry("WORKSPACE-HISTORY-MENU", "History button opens the Session history menu: Export and Import",
  W(602, 603, 604, 605, "APPA-059", "APPD-508"), [
    ...ensureOpen(), click(HISTORY), settle(1.5),
  ], { target: T("menu", "Session history"), caption: "Session history menu: Export history and Import history" }));

// 15. Export dialog and its inline errors (no sessions yet).
const EXPORT = T("button", "Export", { exact: true });
entries.push(entry("WORKSPACE-EXPORT-DIALOG", "Export session history dialog: scope, marking, images; nothing to export; marking check",
  W(604, 606, 608, 609, 610, 611, 616), [
    ...ensureOpen(), click(HISTORY), settle(1), click(T("menuitem", "Export history")), settle(2),
    { still: "MAIN" },
    click(T("checkbox", "Include images")), click(EXPORT), settle(2),
    shot("nothing-to-export", T("dialog", "Export session history"), "Export with no saved chat: Nothing to export"),
    type(T("textbox", "Classification marking"), "CUI ✓ draft"), click(EXPORT), settle(1.5),
    shot("marking-error", T("textbox", "Classification marking"), "Marking must be plain ASCII on one line"),
    key("Escape"), settle(1),
    shot("esc-closed", HISTORY, "Escape closes the dialog"),
  ], { target: T("dialog", "Export session history"), caption: "Export dialog: Sessions scope, optional marking, Include images, Export" }));

// 16. A successful export.
entries.push(entry("WORKSPACE-SESS-EXPORT-OK", "Export one session: Scanning, then the Exported toast with where it was saved",
  W(611, 617, 618), [
    ...quick(Q1), ...reopen(), click(HISTORY), settle(1), click(T("menuitem", "Export history")), settle(2),
    type(T("textbox", "Classification marking"), "UNCLASSIFIED"), click(EXPORT),
    shot("scanning", T("dialog", "Export session history"), "Export pressed: the engine builds and scans the file"),
    settle(2.5),
  ], { target: TOAST, caption: "Exported 1 session: saved as a browser download outside Electron" }, { live: LIVE }));

// 17. An export where the scanner leaves a session out.
entries.push(entry("WORKSPACE-SESS-EXPORT-BLOCKED", "Export with a session the scanner blocks: Sessions left out report",
  W(616, 618, 619), [
    ...quick("Draft the commit message for these staged changes in the \u202Eform\u202C field"), ...reopen(), ...newSess(), ...quick(Q2),
    click(HISTORY), settle(1), click(T("menuitem", "Export history")), settle(2), click(EXPORT), settle(3),
  ], { target: T("dialog", "Sessions left out"), caption: "Sessions left out: the scanner found hidden characters in this one" }, { live: LIVE }));

// 18. Command palette lists sessions.
const PAL = T("textbox", "Search views, settings, sessions, agents and commands");
entries.push(entry("WORKSPACE-SESS-PALETTE", "Ctrl+K lists sidebar sessions and opens one through the guarded switch",
  W(587), [
    ...twoQuick(), key("Control+k"), settle(1), type(PAL, "login form"), settle(1.5),
    { still: "MAIN" },
    key("Enter"), settle(3),
    shot("opened", ROW(2), "Enter opens that session like a sidebar click"),
  ], { target: PAL, caption: "Search lists the session by title with its session hint" }, { live: LIVE }));

// 19. Many sessions: 40-row cap, capped search, a hit older than the 40 listed.
const many = [];
for (let i = 1; i <= 51; i++) {
  if (i > 1) many.push(...newSess());
  many.push(...quick(`Draft the commit message for these staged changes, batch ${i}`));
  if (i === 1) many.push(...reopen());
}
entries.push(entry("WORKSPACE-SESS-MANY", "51 sessions: the list stops at the 40 newest; search caps at 50 and asks for a word; older hit opens",
  W(492, 523, 524, 530, "APPA-077"), [
    ...many, settle(2),
    { do: "scroll", dy: 20000, container: LIST, seconds: 1 }, settle(1),
    shot("list-cap", LIST, "The list shows the 40 newest sessions (batch 51 down to 12)"),
    type(SEARCH, "batch"), settle(2.5),
    { still: "MAIN" },
    { do: "scroll", dy: 20000, container: LIST, seconds: 1 }, settle(1),
    shot("narrow-hint", T("note", "Add a word", { selector: "#sessList > .side-empty" }), "Over 50 matches: Add a word to narrow it"),
    click(T("button", "older hit", { selector: "#sessList > .sess:nth-last-of-type(2)" })), settle(3),
    shot("older-hit-opened", MSG, "A hit older than the 40 listed opens like any row"),
  ], { target: T("note", "match count", { selector: "#sessList .sess-count" }), caption: "Search over every session: Newest 50 of 51 matches" }, { live: LIVE }));

// 20. A long transcript opens on its last 400 messages.
const long = [];
for (let i = 1; i <= 201; i++) long.push(type(MSG, `Draft the commit message for these staged changes, part ${i}`), key("Enter"), { ...waitFor(STOP, "visible", 15), optional: true }, waitFor(STOP, "gone", 60), settle(0.3));
entries.push(entry("WORKSPACE-SESS-LONG", "A 402-message session opens on its last 400 with a note saying so",
  W(569), [
    ...long, settle(1), ...reopen(), ...newSess(), ...quick(Q2),
    click(ROW(2)), settle(8),
    { do: "scroll", dy: -400000, container: T("log", "thread", { selector: "#thread" }), seconds: 1 }, settle(1.5),
  ], { target: T("note", "tail note", { selector: "#thread .thread-tail-note" }), caption: "Showing the last 400 of 402 messages" }, { live: LIVE }));

// 21. Review notes survive a reload.
const REVIEW = T("dialog", "Review changes");
entries.push(entry("WORKSPACE-SESS-REVIEW-NOTES", "An unsent Review changes note is still there after the app reloads",
  W(597), [
    ...spawnLane("Build the penalty shootout mini game"), waitFor(T("button", "Allow", { exact: true }), "visible", 150), settle(1),
    click(T("button", "Review and commit this agent's changes")), waitFor(REVIEW, "visible", 20), settle(2),
    click(T("button", "Add a note on this line", { nth: 2 })), settle(1),
    type(T("textbox", "note", { selector: ".dnr-panel textarea" }), "Keep the canvas size at 480x320"), settle(0.5), key("Control+Enter"), settle(1.5),
    shot("note-added", REVIEW, "A line note added in Review changes, not sent yet"),
    { do: "navigate", to: "/" }, settle(5),
    click(FLEET), settle(2.5), click(T("button", "Review and commit this agent's changes")), waitFor(REVIEW, "visible", 20), settle(2.5),
  ], { target: REVIEW, caption: "After a reload the unsent note is restored in Review changes" }, { live: LIVE }));

process.stdout.write(`${JSON.stringify({ version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries }, null, 2)}\n`);
