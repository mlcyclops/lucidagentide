// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generates docs/parity/captures/areas/SECURITY.part-bell.manifest.json (SECURITY slice: goals, Needs you bell,
// notifications card, incidents, CUI first run, device login). Run B entries (INCIDENT-*, CUI-*) need
// bell-seed-watch.mjs running beside the capture (seeded incidents, unanswered gov question).
import { writeFileSync } from "node:fs";
import { join } from "node:path";

const OUT = join(import.meta.dirname, "..", "SECURITY.part-bell.manifest.json");
const T = (role, name, selector, extra = {}) => ({ role, name, ...(selector ? { selector } : {}), ...extra });
const click = (t) => ({ do: "click", target: t });
const hover = (t) => ({ do: "hover", target: t });
const type = (t, text) => ({ do: "type", target: t, text });
const key = (keys) => ({ do: "key", keys });
const settle = (seconds) => ({ do: "settle", seconds });
const waitFor = (t, timeout_s = 60, state = "visible") => ({ do: "wait_for", target: t, state, timeout_s });
const navigate = (to) => ({ do: "navigate", to });

// ── shared targets ─────────────────────────────────────────────────────────────────────────────
const FLEET = T("button", "LUCID Fleet - hub and agents");
const BELL1 = T("button", "Needs you: 1 open", "#tbAttn");
const BELL0 = T("button", "Needs you: nothing open", "#tbAttn");
const MENU = T("menu", "Needs you", ".attn-menu");
const SETTINGS = T("button", "Settings");
const NOTIF_CARD_BTN = T("button", "Notifications needs you · sound · per kind", "[data-setcard=\"notifications\"]");
const ATTN_ON = T("checkbox", "Show system notifications - LUCID tells you when an agent needs you, even while its window is in the background. Nothing is shown for the agent you are looking at.", "#attnOn");
const GOAL_BTN = T("button", "Goal", "[data-orbit-goal]");
const GOAL_TITLE = T("textbox", "goal", "[data-goal-title]", { exact: true });
const GOAL_CRIT = T("textbox", "success criteria one per line", "[data-goal-criteria]");
const GOAL_START = T("button", "Start goal", "[data-goal-start]");

const dockSpawn = [
  click(FLEET), settle(1.5),
  click(T("button", "Agent", "[data-fleet-add]")), settle(1),
  click(T("button", "Spawn", "[data-spawn-go]")),
  waitFor(BELL1, 90), settle(1),
  // Run 1 (2026-12-22): the bell passed this wait, then was hidden at the first walk step (#tbAttn rect 0). The bell
  // drops an item when the composer views its lane in a focused window (attention_bell.ts:100-105), so the setup ends
  // on the main composer and re-checks the bell; if it still goes, the error now names the wait, not the click.
  click(T("textbox", "Message the agent", "#input")), settle(1),
  waitFor(BELL1, 15),
];
const orbit = [
  click(FLEET), settle(1.5),
  click(T("button", "More", "[data-fleet-more]")), settle(1),
  click(T("menuitem", "Orbit view")), settle(2),
];
const openGoal = [click(GOAL_BTN), settle(1.5)];
const setGoal = [
  type(GOAL_TITLE, "Ship release 2.4 safely"),
  type(GOAL_CRIT, "Every test passes on CI\nThe release notes name each change"),
  settle(1), click(GOAL_START), settle(2),
];
const openSettingsCard = [
  click(SETTINGS), settle(1.5),
  click(T("button", "Appearance")), settle(1),
  click(NOTIF_CARD_BTN), settle(1),
];

const entries = [];
const E = (o) => entries.push({ still_at: "end", ...o, setup: o.setup ?? [] });

// ── Notifications settings card ────────────────────────────────────────────────────────────────
E({
  id: "SECURITY-NOTIFICATIONS-SETTINGS",
  rows: ["SECURITY-199", "SECURITY-200", "SECURITY-201", "SECURITY-202", "SECURITY-203", "SECURITY-204", "SECURITY-205", "SECURITY-206", "SECURITY-207", "APPD-367"],
  title: "Settings > Appearance > Notifications card, switches and both notes",
  steps: [...openSettingsCard, hover(ATTN_ON), settle(1.5), { do: "scroll", dy: 220, container: ATTN_ON }, settle(1)],
  stills: [{ after_step: 7, name: "switches", annotate: { target: ATTN_ON, caption: "Notifications card: system notifications on, sound off, four per-kind switches on" } }],
  annotate: { target: T("generic", "System notifications come from the LUCID desktop app", "[data-sec=\"notifications\"] .set-coll-body > .set-note:last-child"), caption: "Browser-view note: OS notifications come from the desktop app; here the bell shows them" },
});
E({
  id: "SECURITY-NOTIFICATIONS-TOGGLE",
  rows: ["SECURITY-200", "SECURITY-208", "APPD-367"],
  title: "Switching system notifications off disables the other switches",
  steps: [...openSettingsCard, click(ATTN_ON), settle(1.5)],
  annotate: { target: T("checkbox", "Play a sound - the system's notification sound.", "#attnSound"), caption: "Switching system notifications off disables the sound and per-kind switches" },
});
E({
  id: "SECURITY-NOTIFICATIONS-SEARCH",
  rows: ["SECURITY-199"],
  title: "Settings search for \"bell\" finds the Notifications card",
  steps: [click(SETTINGS), settle(1.2), type(T("searchbox", "Search settings"), "bell"), settle(1.5)],
  annotate: { target: NOTIF_CARD_BTN, caption: "Settings search \"bell\" lists the Notifications card" },
});

// ── Needs you bell ─────────────────────────────────────────────────────────────────────────────
E({
  id: "SECURITY-BELL-OPEN",
  rows: ["SECURITY-165", "SECURITY-167", "SECURITY-168", "SECURITY-169", "SECURITY-170", "SECURITY-172", "SECURITY-183", "APPA-032", "APPD-348"],
  title: "A spawned agent waiting for its first prompt shows the bell; the dropdown lists it",
  setup: dockSpawn,
  steps: [settle(0.5), click(BELL1), settle(2)],
  stills: [{ after_step: 0, name: "bell", annotate: { target: BELL1, caption: "Needs you bell appears in the title bar with a count of 1" } }],
  annotate: { target: MENU, caption: "Dropdown: Needs you, 1 open, the agent row reads Waiting on you · now" },
});
E({
  id: "SECURITY-BELL-KEYS",
  rows: ["SECURITY-175", "SECURITY-176"],
  title: "Dropdown keys: first row focused, arrows move, Esc closes and focus returns to the bell",
  setup: dockSpawn,
  steps: [click(BELL1), settle(1), key("ArrowDown"), settle(1), key("Escape"), settle(1.5)],
  stills: [{ after_step: 3, name: "row-focused", annotate: { target: T("menuitem", "sample-platform", "[data-attn-lane]"), caption: "Dropdown open: the row has keyboard focus (arrows cycle rows)" } }],
  annotate: { target: BELL1, caption: "Esc closes the dropdown and focus returns to the bell" },
});
E({
  id: "SECURITY-BELL-CLEAR",
  rows: ["SECURITY-166", "SECURITY-171", "SECURITY-174"],
  title: "Clear all ends every item; the empty bell stays while focused, then leaves",
  setup: dockSpawn,
  steps: [click(BELL1), settle(1), click(T("button", "Clear all", ".attn-clear")), settle(2), key("Escape"), settle(1), click(T("textbox", "Message the agent", "#input")), settle(1.5)],
  stills: [
    { after_step: 3, name: "all-clear", annotate: { target: MENU, caption: "Clear all: the dropdown reads all clear, Nothing needs you right now" } },
    { after_step: 5, name: "focused-empty", annotate: { target: BELL0, caption: "Esc: the empty bell stays while it holds focus (Needs you: nothing open)" } },
  ],
  annotate: { target: T("button", "Ask Lucid", null, { nth: 0 }), caption: "Focus moved on: the empty bell is gone from the title bar (it sat left of Ask Lucid)" },
});
E({
  id: "SECURITY-BELL-ROW",
  rows: ["SECURITY-173"],
  title: "Choosing a dropdown row opens that agent and ends its item",
  setup: dockSpawn,
  steps: [click(BELL1), settle(1), click(T("menuitem", "sample-platform", "[data-attn-lane]")), settle(2)],
  annotate: { target: T("textbox", "Message the agent", "#input"), caption: "Row choice closes the menu, attaches the composer to the agent and ends its item" },
});
E({
  id: "SECURITY-BELL-VIEW-ENDS",
  rows: ["SECURITY-179"],
  title: "Looking at the agent in a focused window ends its open item",
  setup: dockSpawn,
  steps: [click(T("button", "Talk to this agent from the main chat")), settle(4.5)],
  annotate: { target: T("textbox", "Message the agent", "#input"), caption: "Composer attached to the waiting agent: its item ends and the bell leaves the title bar" },
});
E({
  id: "SECURITY-BELL-APPROVAL",
  rows: ["SECURITY-181", "SECURITY-172"],
  title: "An agent asking for approval raises a Needs approval item",
  setup: dockSpawn,
  steps: [
    type(T("textbox", "Prompt this agent…", "#fleetDock textarea, #fleetDock input[type=text]"), "Write the release notes and changelog"), key("Enter"),
    waitFor(T("button", "Allow once"), 120), settle(2),
    click(BELL1), settle(2),
  ],
  annotate: { target: MENU, caption: "Bell row reads Needs approval for the agent asking to run a command" },
});
E({
  id: "SECURITY-BELL-FINISHED",
  rows: ["SECURITY-184", "SECURITY-172"],
  title: "An agent finishing a turn raises a Finished item",
  setup: dockSpawn,
  steps: [
    type(T("textbox", "Prompt this agent…", "#fleetDock textarea, #fleetDock input[type=text]"), "Suggest next steps that a second agent could do in parallel"), key("Enter"),
    settle(15), click(BELL1), settle(2),
  ],
  annotate: { target: MENU, caption: "Bell row reads Finished once the agent's turn ends" },
});

// ── Fleet goal (orbit side panel) ──────────────────────────────────────────────────────────────
E({
  id: "SECURITY-GOAL-FORM",
  rows: ["SECURITY-138"],
  title: "Start goal with no title is refused with a reason",
  setup: [...orbit, ...openGoal],
  steps: [click(GOAL_START), settle(1.5)],
  annotate: { target: GOAL_START, caption: "Start goal refuses an empty goal: The goal needs a title." },
});
E({
  id: "SECURITY-GOAL-SET",
  rows: ["SECURITY-138", "SECURITY-139", "SECURITY-140"],
  title: "Start a goal, then tick a criterion and watch progress",
  setup: [...orbit, ...openGoal],
  steps: [...setGoal, click(T("checkbox", "Every test passes on CI", "[data-goal-crit]")), settle(2)],
  stills: [{ after_step: 4, name: "started", annotate: { target: T("generic", "Ship release 2.4 safely", ".orbit-goal-title"), caption: "Goal started: title, active pill, 0 of 2 criteria, spend and time against the caps" } }],
  annotate: { target: T("checkbox", "Every test passes on CI", "[data-goal-crit]"), caption: "Ticked criterion: progress reads 1 of 2 criteria met" },
});
E({
  id: "SECURITY-GOAL-CONTROLS",
  rows: ["SECURITY-141", "SECURITY-142", "SECURITY-143", "SECURITY-144"],
  title: "Goal Pause, Resume, Cancel goal, Dismiss",
  setup: [...orbit, ...openGoal],
  steps: [
    ...setGoal, // 0-4
    click(T("button", "Pause", "[data-goal-control=\"pause\"]")), settle(1.5), // 5-6
    click(T("button", "Resume", "[data-goal-control=\"resume\"]")), settle(1.5), // 7-8
    click(T("button", "Cancel goal", "[data-goal-control=\"cancel\"]")), settle(1.5), // 9-10
    click(T("button", "Dismiss", "[data-goal-control=\"dismiss\"]")), settle(1.5), // 11-12
  ],
  stills: [
    { after_step: 6, name: "paused", annotate: { target: T("button", "Resume", "[data-goal-control=\"resume\"]"), caption: "Pause: the pill reads paused and Pause becomes Resume" } },
    { after_step: 8, name: "resumed", annotate: { target: T("button", "Pause", "[data-goal-control=\"pause\"]"), caption: "Resume: the goal is active again" } },
    { after_step: 10, name: "cancelled", annotate: { target: T("button", "Dismiss", "[data-goal-control=\"dismiss\"]"), caption: "Cancel goal: the goal is cancelled and only Dismiss is left" } },
  ],
  annotate: { target: GOAL_START, caption: "Dismiss clears the cancelled goal; the empty goal form is back" },
});
E({
  id: "SECURITY-GOAL-BLOCKED",
  rows: ["SECURITY-139", "SECURITY-146"],
  title: "A goal past its time cap is blocked by the heartbeat",
  setup: [...orbit, ...openGoal],
  steps: [
    type(GOAL_TITLE, "Ship release 2.4 safely"),
    type(GOAL_CRIT, "Every test passes on CI"),
    click(T("spinbutton", "time cap (hours)", "[data-goal-hours]")), key("Control+A"), key("Backspace"), // 2-4
    type(T("spinbutton", "time cap (hours)", "[data-goal-hours]"), "0.01"), settle(0.5), // 5-6
    click(GOAL_START), settle(2), // 7-8
    settle(55), // 9: heartbeat ticks every 10 s; the 36 s cap is passed
  ],
  stills: [{ after_step: 8, name: "started", annotate: { target: T("generic", "Ship release 2.4 safely", ".orbit-goal-title"), caption: "Goal started with a 36 s time cap (0.01 h)" } }],
  annotate: { target: T("generic", "Blocked, time cap reached", ".orbit-goal-why"), caption: "Heartbeat blocks the goal: time cap reached, with what to do next" },
});
E({
  id: "SECURITY-GOAL-TASKS",
  rows: ["SECURITY-148", "SECURITY-150", "SECURITY-151", "SECURITY-154", "SECURITY-155"],
  title: "Goal task board: add a task (refused without a check, then accepted), review and pass it",
  setup: [
    ...orbit,
    click(T("button", "Agent", "[data-orbit-spawn]", { exact: true })), settle(1.5),
    click(T("button", "Create agent", "[data-spawnp-go]")),
    waitFor(BELL1, 90), settle(1),
    ...openGoal, ...setGoal,
  ],
  steps: [
    click(T("DisclosureTriangle", "Add a task", ".orbit-task-new summary")), settle(1), // 0-1
    type(T("textbox", "task", "[data-task-title]", { exact: true }), "Plan follow-up work"), // 2
    type(T("textbox", "instructions", "[data-task-prompt]", { exact: true }), "Suggest next steps that a second agent could do in parallel"), // 3
    type(T("textbox", "deliver", "[data-task-contract]", { exact: true }), "A short list of next steps"), // 4
    click(T("button", "Add task", "[data-task-add]")), settle(1.5), // 5-6
    type(T("textbox", "acceptance checks one per line; \"$ \" runs a command", "[data-task-checks]"), "Each next step names the file it touches"), // 7
    click(T("button", "Add task", "[data-task-add]")), settle(2), // 8-9
    waitFor(T("button", "Passes", "[data-task-pass][data-pass=\"1\"]"), 120), settle(1.5), // 10-11
    click(T("button", "Passes", "[data-task-pass][data-pass=\"1\"]")), settle(3), // 12-13
  ],
  stills: [
    { after_step: 6, name: "no-check", annotate: { target: T("button", "Add task", "[data-task-add]"), caption: "Add task refuses a task without an acceptance check (AOS-1)" } },
    { after_step: 9, name: "running", annotate: { target: T("generic", "t-1 Plan follow-up work", ".orbit-task[data-task-status]"), caption: "Task t-1 dispatched to the agent: status working, attempt 1 of 2" } },
    { after_step: 11, name: "needs-review", annotate: { target: T("generic", "t-1 Plan follow-up work", ".orbit-task[data-task-status=\"needs_review\"]"), caption: "Work turn done: needs your review, with Passes and Reject on the person's check" } },
  ],
  annotate: { target: T("generic", "t-1 Plan follow-up work", ".orbit-task[data-task-status]"), caption: "Passes ticked: the task is done and the board reads 1/1 done" },
});
E({
  id: "SECURITY-GOAL-TASK-CANCEL",
  rows: ["SECURITY-154", "SECURITY-156"],
  title: "Cancel a goal task from its row",
  setup: [
    ...orbit,
    click(T("button", "Agent", "[data-orbit-spawn]", { exact: true })), settle(1.5),
    click(T("button", "Create agent", "[data-spawnp-go]")),
    waitFor(BELL1, 90), settle(1),
    ...openGoal, ...setGoal,
  ],
  steps: [
    click(T("DisclosureTriangle", "Add a task", ".orbit-task-new summary")), settle(1),
    type(T("textbox", "task", "[data-task-title]", { exact: true }), "Draft release notes"),
    type(T("textbox", "instructions", "[data-task-prompt]", { exact: true }), "Write the release notes and changelog for 2.4"),
    type(T("textbox", "acceptance checks one per line; \"$ \" runs a command", "[data-task-checks]"), "Each change in CHANGELOG.md is named"),
    click(T("button", "Add task", "[data-task-add]")), settle(2), // 5-6
    click(T("button", "Cancel task", "[data-task-cancel]")), settle(2), // 7-8
  ],
  stills: [{ after_step: 6, name: "running", annotate: { target: T("button", "Cancel task", "[data-task-cancel]"), caption: "A running task offers its cancel (x) on the row" } }],
  annotate: { target: T("generic", "t-1 Draft release notes", ".orbit-task[data-task-status=\"cancelled\"]"), caption: "Cancelled task: the row reads canceled and loses its cancel button" },
});

// ── Device-code login (Settings > Models & providers > OpenAI) ────────────────────────────────
E({
  id: "SECURITY-DEVICE-LOGIN",
  rows: ["SECURITY-162"],
  title: "OpenAI card offers Connect with a device code",
  steps: [
    click(SETTINGS), settle(1),
    click(T("button", "Models & providers")), settle(0.8),
    click(T("button", "PROVIDERS U.S. frontier · key or OAuth")), settle(1),
    click(T("DisclosureTriangle", "OpenAI · ChatGPT")), settle(0.8),
    hover(T("button", "Connect with a device code")), settle(1.2), // 8-9
    click(T("button", "Connect with a device code")), settle(3), // 10-11
  ],
  stills: [{ after_step: 9, name: "control", annotate: { target: T("button", "Connect with a device code"), caption: "OpenAI card: Connect with a device code, beside Connect via OAuth" } }],
  annotate: { target: T("generic", "device sign-in", ".oauth-showcode-box"), caption: "Device sign-in started against the QA broker, which prints no code: the card says why" },
});

// ── Run B: seeded incidents (seed-watch.mjs) ───────────────────────────────────────────────────
const ID = { unclean: "20260115T091000Z-p777", session: "20260115T090000Z-llll", leftover: "20260115T085000Z-i000", engineOk: "20260115T084000Z-eeee" };
const notice = (sel) => T("status", "incident notice", sel);
E({
  id: "SECURITY-INCIDENT-NOTICES",
  rows: ["SECURITY-209", "SECURITY-212", "SECURITY-213", "SECURITY-214", "SECURITY-215", "SECURITY-216", "SECURITY-217", "APPC-197"],
  title: "Launch after an unclean exit with unseen incidents: startup notice plus one notice per incident",
  steps: [settle(1.5)],
  annotate: { target: notice("#recoveryNotice"), caption: "Startup notice, then one notice per unseen incident, each with Submit report and Dismiss" },
});
E({
  id: "SECURITY-INCIDENT-MORE",
  rows: ["SECURITY-212", "SECURITY-217"],
  title: "A reload shows the next unseen incidents (agent failed, recovery exhausted, engine not restarted)",
  steps: [navigate("/"), settle(4)],
  annotate: { target: notice(".recovery-note"), caption: "Next three unseen incidents: agent process, recovery out of attempts, engine not restarted" },
});
E({
  id: "SECURITY-INCIDENT-SUBMIT",
  rows: ["SECURITY-218", "SECURITY-219", "SECURITY-220", "SECURITY-225", "SECURITY-227", "SECURITY-231"],
  title: "Submit report opens the redacted, summary-only Submit dialog; Esc closes it",
  steps: [click(T("button", "Submit report", `#incidentNotice-${ID.leftover} .btn-mini.ok`, { nth: 2 })), settle(1.5), key("Escape"), settle(1)],
  still_at: 1,
  stills: [{ after_step: 3, name: "closed", annotate: { target: notice(`#incidentNotice-${ID.leftover}`), caption: "Esc closes the Submit dialog; the notice stays" } }],
  annotate: { target: T("dialog", "Submit an incident report", "#incidentSubmit .modal"), caption: "Submit dialog: redaction note, GitHub is public, summary-only preview, Open issue focused" },
});
E({
  id: "SECURITY-INCIDENT-COPY",
  rows: ["SECURITY-223", "SECURITY-224"],
  title: "Copy full report copies the redacted markdown",
  steps: [click(T("button", "Submit report", `#incidentNotice-${ID.leftover} .btn-mini.ok`, { nth: 2 })), settle(1.5), click(T("button", "Copy full report", "[data-inc=\"copy\"]")), settle(1.5)],
  annotate: { target: T("generic", "Report copied", ".toast"), caption: "Copy full report: toast tells the user to review it before pasting it anywhere" },
});
E({
  id: "SECURITY-INCIDENT-DISMISS",
  rows: ["SECURITY-210"],
  title: "Dismiss removes an incident notice",
  steps: [settle(0.5), click(T("button", "Dismiss", `#incidentNotice-${ID.session} .recovery-note-acts button:last-child`, { exact: true, nth: 1 })), settle(1)],
  stills: [{ after_step: 0, name: "before", annotate: { target: notice(`#incidentNotice-${ID.session}`), caption: "Before: the session-restore incident notice with Dismiss" } }],
  annotate: { target: notice(".recovery-note"), caption: "Dismiss removed that notice; the others stay" },
});

// ── Run B: first-run Government/CUI step (seed-watch.mjs keeps the question unanswered) ────────
const govAsk = [navigate("/"), settle(4), waitFor(T("dialog", "Do you handle Government CUI?", "#govGate .modal"), 30), settle(1)];
const GOV_DLG = T("dialog", "Do you handle Government CUI?", "#govGate .modal");
const SETUP_DLG = T("dialog", "Set up CUI (gov) mode", "#govSetup .modal");
E({
  id: "SECURITY-CUI-GOV-ASK",
  rows: ["SECURITY-254"],
  title: "First run asks: Do you handle Government CUI?",
  steps: govAsk,
  annotate: { target: GOV_DLG, caption: "First-run question: Government CUI, with Yes (gov mode) and No (standard use)" },
});
E({
  id: "SECURITY-CUI-GOV-NO",
  rows: ["SECURITY-256"],
  title: "No - standard use closes the question with a Standard mode toast",
  steps: [...govAsk, click(T("button", "No - standard use", "[data-gov=\"no\"]")), settle(1)],
  annotate: { target: T("generic", "Standard mode", ".toast"), caption: "No: toast Standard mode, gov lockdown can be enabled later in Settings" },
});
E({
  id: "SECURITY-CUI-SETUP",
  rows: ["SECURITY-255", "SECURITY-258", "SECURITY-259", "SECURITY-260", "SECURITY-261", "SECURITY-262"],
  title: "Yes opens the CUI setup dialog with token steps, key field and prefilled CIV endpoint",
  steps: [...govAsk, click(T("button", "Yes - set up CUI (gov) mode", "[data-gov=\"yes\"]")), settle(2)],
  annotate: { target: SETUP_DLG, caption: "CUI setup: token steps, AskSage API key (focused), CIV endpoint prefilled, where it lives" },
});
E({
  id: "SECURITY-CUI-SETUP-EMPTY",
  rows: ["SECURITY-264"],
  title: "Save & turn on Lockdown with no key is refused",
  steps: [...govAsk, click(T("button", "Yes - set up CUI (gov) mode", "[data-gov=\"yes\"]")), settle(2), click(T("button", "Save & turn on Lockdown", "#govSetupSave")), settle(1)],
  annotate: { target: T("generic", "Paste your AskSage API key to turn on lockdown", "#govSetupErr"), caption: "No key: lockdown is refused with a pointer to I'll add it later" },
});
E({
  id: "SECURITY-CUI-SETUP-LATER",
  rows: ["SECURITY-265"],
  title: "I'll add it later keeps the endpoint, leaves lockdown off and opens Settings on AskSage",
  steps: [...govAsk, click(T("button", "Yes - set up CUI (gov) mode", "[data-gov=\"yes\"]")), settle(2), click(T("button", "I'll add it later", "#govSetupLater")), settle(2.5)],
  annotate: { target: T("generic", "Finish CUI setup in Settings", ".toast"), caption: "Later: toast Finish CUI setup in Settings, Settings opened on the AskSage gov gateway" },
});

const m = { version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries };
writeFileSync(OUT, `${JSON.stringify(m, null, 2)}\n`);
const runB = entries.filter((e) => /INCIDENT|CUI/.test(e.id)).map((e) => e.id);
console.log(`${entries.length} entries, ${entries.reduce((n, e) => n + 1 + (e.stills?.length ?? 0), 0)} stills`);
console.log(`RUN_A=${entries.filter((e) => !runB.includes(e.id)).map((e) => e.id).join(",")}`);
console.log(`RUN_B=${runB.join(",")}`);
