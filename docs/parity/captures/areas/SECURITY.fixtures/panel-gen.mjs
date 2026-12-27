// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generator for docs/parity/captures/areas/SECURITY.part-panel.manifest.json: node panel-gen.mjs (from this folder).
import { writeFileSync } from "node:fs";

const OUT = new URL("../SECURITY.part-panel.manifest.json", import.meta.url).pathname;
const MANAGED = "Managed-policy run: docs/parity/captures/areas/SECURITY.fixtures/panel-run.sh managed. It runs the capture in a private user+mount namespace whose /etc is an overlay holding /etc/lucidagentide/managed-config.json (0644, from panel-managed-config.json); start_qa_fleet.mjs drops LUCID_MANAGED_CONFIG, so the env-var path cannot be used.";

const T = (role, name, extra = {}) => ({ role, name, ...extra });
const settle = (s) => ({ do: "settle", seconds: s });
const click = (target, extra = {}) => ({ do: "click", target, ...extra });
const hover = (target) => ({ do: "hover", target });
const type = (target, text) => ({ do: "type", target, text });
const key = (k) => ({ do: "key", keys: k });
const waitFor = (target, timeout_s = 30, state = "visible") => ({ do: "wait_for", target, state, timeout_s });
const scrollTo = (target) => ({ do: "scroll", target });

const INPUT = T("textbox", "Message the agent");
const SEND = T("button", "Send", { exact: true });
const SECURITY = T("button", "Security");
const MEMORY = T("button", "Memory & context");
const TOAST = T("status", "Toast", { selector: ".toast" });
const TOAST_ALERT = T("alert", "Toast", { selector: ".toast" });
const PALETTE = T("textbox", "Search views, settings, sessions, agents and commands");
const acc = (name, key) => T("button", name, { selector: `[data-acc-toggle="${key}"]` });

const prompt = (text) => [type(INPUT, text), settle(1), click(SEND)];
const PCI = "Ship a PCI-safe checkout microservice";
const REL = "Write the release notes and changelog";
const execAsk = (text, wantName) => [...prompt(text), waitFor(T("button", wantName, { exact: true }), 120), settle(1.5)];
const openSettingsCard = (query) => [click(T("button", "Settings")), settle(1.2), type(T("searchbox", "Search settings"), query), settle(0.8), key("Enter"), settle(1.5)];
const DEV_TOGGLE = T("checkbox", "Developer mode - reveal a read-only Logs panel in the rail (telemetry, run lineage, transcripts, gate-block audit) and turn on AskSage tool-call diagnostics. Read-only, on this machine, off by default.", { selector: "#devModeToggle" });

// KG import of a two-file markdown folder whose text carries hidden Unicode (zero-width + bidi overrides): the KB
// scanner blocks both sources and each block becomes a live gate block in the Security panel. The folder lives in the
// run's TMPDIR (written by panel-run.sh), two levels above the QA home TMPDIR/lucid-qa-fleet-8040/home.
const kbImportBlocked = [
  click(T("button", "Add files and more")), settle(1),
  click(T("menuitem", "Knowledge")), settle(1),
  click(T("menuitem", "Add an Obsidian vault or folder", { selector: "[data-kb-add]" })), settle(1.5),
  click(T("button", "Home", { exact: true })), settle(1),
  click(T("button", "Up", { exact: true })), settle(1),
  click(T("button", "Up", { exact: true })), settle(1),
  click(T("button", "vendor-notes")), settle(1),
  click(T("button", "Use this folder")), settle(1.2),
  key("Enter"), settle(8),
];

const e = [];
const add = (o) => e.push(o);

// ── Security panel ───────────────────────────────────────────────────────────────────────────────────
add({
  id: "SECURITY-SANDBOX",
  rows: ["SECURITY-090", "SECURITY-096", "APPC-218", "APPA-111", "APPA-507"],
  title: "Security panel: Runtime sandbox section auto-opened on a host with no sandbox backend",
  steps: [click(SECURITY), settle(2), hover(acc("Runtime sandbox", "sec.sandbox")), settle(1)],
  still_at: "end",
  annotate: { target: acc("Runtime sandbox", "sec.sandbox"), caption: "Runtime sandbox: not isolated, disclosed passthrough on Linux" },
});
add({
  id: "SECURITY-REVIEW-QUEUES",
  rows: ["SECURITY-269", "APPC-216", "APPC-217", "APPC-224", "APPC-225", "APPC-226", "APPA-012"],
  title: "Security panel: Quarantine review, Approval queue and Findings overview with nothing active",
  steps: [click(SECURITY), settle(2), click(acc("Runtime sandbox", "sec.sandbox")), settle(1), click(acc("Findings overview", "sec.findings")), settle(1.5)],
  still_at: "end",
  annotate: { target: acc("Quarantine review", "sec.quarantine"), caption: "Empty queues: Nothing awaiting review, No approvals waiting" },
});
add({
  id: "SECURITY-INFO-TIP",
  rows: ["APPA-509", "APPC-271", "APPC-216"],
  title: "Security panel: the Active protection info dot shows where findings are stored (DuckDB)",
  steps: [click(SECURITY), settle(2), hover(T("button", "How findings are stored", { selector: "#secInfo" })), settle(1.5)],
  still_at: "end",
  annotate: { target: T("button", "How findings are stored", { selector: "#secInfo" }), caption: "Info dot: findings live in a local DuckDB store" },
});

// ── Exec approval dialog and its choices ─────────────────────────────────────────────────────────────
add({
  id: "SECURITY-EXEC-DIALOG",
  rows: ["SECURITY-034"],
  title: "A compound shell command shows the exec approval dialog with only once, this turn or block",
  steps: execAsk(REL, "Allow once (this command)"),
  still_at: "end",
  annotate: { target: T("button", "Allow once (this command)", { exact: true }), caption: "Compound command: allow once, rest of turn or block only" },
});
add({
  id: "SECURITY-EXEC-ALLOW-ONCE",
  rows: ["SECURITY-037"],
  title: "Allow once approves this one call and the agent runs it",
  steps: [...execAsk(REL, "Allow once (this command)"), click(T("button", "Allow once (this command)", { exact: true })), settle(0.8)],
  still_at: "end",
  annotate: { target: TOAST, caption: "Allow once: Allowed toast, the command runs, nothing is remembered" },
});
add({
  id: "SECURITY-EXEC-ALLOW-TURN",
  rows: ["SECURITY-038"],
  title: "Allow for the rest of this turn approves the call and later risky calls of the same turn",
  steps: [...execAsk(REL, "Allow for the rest of this turn"), click(T("button", "Allow for the rest of this turn", { exact: true })), settle(0.8)],
  still_at: "end",
  annotate: { target: TOAST, caption: "Allow for the rest of this turn: Allowed toast" },
});
add({
  id: "SECURITY-EXEC-DIALOG-FULL",
  rows: ["SECURITY-034", "SECURITY-039", "SECURITY-040"],
  title: "A single unknown program shows the full exec dialog, including always allow this program and every command",
  steps: execAsk(PCI, "Always allow this program"),
  still_at: "end",
  annotate: { target: T("button", "Always allow this program", { exact: true }), caption: "Single program: five choices incl. always allow program and every command" },
});
add({
  id: "SECURITY-EXEC-ALLOW-PROGRAM",
  rows: ["SECURITY-039"],
  title: "Always allow this program approves the call and pins the program",
  steps: [...execAsk(PCI, "Always allow this program"), click(T("button", "Always allow this program", { exact: true })), settle(0.8)],
  still_at: "end",
  annotate: { target: TOAST, caption: "Always allow this program: Allowed toast, bun is pinned" },
});
add({
  id: "SECURITY-EXEC-DANGER",
  rows: ["SECURITY-040"],
  title: "Always allow every command turns on the exec danger mode",
  steps: [...execAsk(PCI, "Always allow every command"), hover(T("button", "Always allow every command", { exact: true })), settle(0.8), click(T("button", "Always allow every command", { exact: true })), settle(0.8)],
  still_at: "end",
  stills: [{ after_step: 6, name: "choice", annotate: { target: T("button", "Always allow every command", { exact: true }), caption: "The danger choice is styled apart from the others" } }],
  annotate: { target: TOAST, caption: "Always allow every command: Allowed toast" },
});
add({
  id: "SECURITY-EXEC-DENY",
  rows: ["SECURITY-041"],
  title: "Block refuses the call; the agent takes its deny path",
  steps: [...execAsk(PCI, "Block"), click(T("button", "Block", { exact: true })), settle(0.8)],
  still_at: "end",
  annotate: { target: TOAST_ALERT, caption: "Block: the agent won't run that command" },
});

// ── Developer Logs: gate decisions and the SIEM export, after one real exec decision ─────────────────
add({
  id: "SECURITY-SIEM-LOGS",
  rows: ["SECURITY-240", "SECURITY-241", "SECURITY-045", "APPC-230", "APPC-231", "APPC-233", "APPC-234", "APPC-239", "APPC-249", "APPD-429", "APPD-656"],
  title: "After an exec decision, Developer mode reveals Logs with gate decisions and the SIEM export",
  steps: [
    ...execAsk(PCI, "Allow once (this command)"), click(T("button", "Allow once (this command)", { exact: true })), settle(2),
    ...openSettingsCard("Developer"), click(DEV_TOGGLE), settle(3),
    click(T("button", "Close settings")), settle(1),
    click(T("button", "Logs", { selector: "#railLogs" })), settle(3),
    click(acc("Exec / egress gate decisions", "dev.gate")), settle(1.5),
    click(acc("Security event export (SIEM)", "dev.audit")), settle(2),
  ],
  still_at: "end",
  stills: [
    { after_step: 14, name: "dev-toggle", annotate: { target: DEV_TOGGLE, caption: "Developer mode on: a read-only Logs panel joins the rail" } },
    { after_step: 18, name: "logs", annotate: { target: T("button", "Logs", { selector: "#railLogs" }), caption: "Logs panel: chips, telemetry, transcripts, lineage, audits" } },
    { after_step: 20, name: "gate", annotate: { target: acc("Exec / egress gate decisions", "dev.gate"), caption: "Exec / egress gate decisions: why each call was prompted" } },
  ],
  annotate: { target: acc("Security event export (SIEM)", "dev.audit"), caption: "SIEM export: sink delivery counts and recent events with tier" },
});

// ── AI-authored code ledger ──────────────────────────────────────────────────────────────────────────
add({
  id: "SECURITY-AILOC",
  rows: ["SECURITY-243", "SECURITY-244", "SECURITY-248"],
  title: "Command palette opens the AI-authored code ledger in Memory (empty)",
  steps: [key("Control+K"), settle(1), type(PALETTE, "AI-authored"), settle(1.5), key("Enter"), settle(2)],
  still_at: "end",
  annotate: { target: acc("AI-authored code", "mem.ailoc"), caption: "AI-authored code ledger: none yet" },
});
add({
  id: "SECURITY-AILOC-DATA",
  rows: ["SECURITY-242", "SECURITY-243", "SECURITY-245", "SECURITY-246", "SECURITY-247"],
  title: "After the agent edits files, the AI-authored code ledger shows lines per model and repo",
  steps: [...execAsk(PCI, "Allow once (this command)"), click(T("button", "Allow once (this command)", { exact: true })), settle(2), key("Control+K"), settle(1), type(PALETTE, "AI-authored"), settle(1.5), key("Enter"), settle(2.5)],
  still_at: "end",
  annotate: { target: acc("AI-authored code", "mem.ailoc"), caption: "AI-authored code: lines added and removed per model and repo" },
});

// ── Settings: network posture and CUI lockdown ───────────────────────────────────────────────────────
add({
  id: "SECURITY-SETTINGS-NETWORK",
  rows: ["SECURITY-062"],
  title: "Network whitelist card: the Allow all websites + local LAN posture, on by default",
  steps: [...openSettingsCard("Network Whitelist"), hover(T("checkbox", "Allow all websites + local LAN - reach any site + your local network without asking.", { selector: "#wlAllowAll" })), settle(1)],
  still_at: "end",
  annotate: { target: T("checkbox", "Allow all websites + local LAN - reach any site + your local network without asking.", { selector: "#wlAllowAll" }), caption: "Allow all websites + local LAN posture, whitelist on standby" },
});
add({
  id: "SECURITY-SETTINGS-ASKSAGE",
  rows: ["SECURITY-131", "SECURITY-133", "APPD-427"],
  title: "AskSage gov gateway card: CUI lockdown toggle refused without an AskSage or enclave route",
  steps: [...openSettingsCard("AskSage gov gateway"), click(T("checkbox", "CUI lockdown - Only AskSage (CUI-authorized) and local DGX enclave services. Direct providers are hidden in the model picker.", { selector: "#asksageOnly" })), settle(1.2)],
  still_at: "end",
  stills: [{ after_step: 7, name: "toast", annotate: { target: TOAST_ALERT, caption: "Lockdown refused: no AskSage key or enclave provider" } }],
  annotate: { target: T("checkbox", "CUI lockdown - Only AskSage (CUI-authorized) and local DGX enclave services. Direct providers are hidden in the model picker.", { selector: "#asksageOnly" }), caption: "CUI lockdown label; the toggle stays off without a route" },
});

// ── Live gate blocks (KB import of hidden-Unicode notes) ─────────────────────────────────────────────
add({
  id: "SECURITY-LIVE-BLOCKS",
  rows: ["SECURITY-271", "APPC-219", "APPC-220", "APPC-221", "APPC-217", "APPC-291", "APPA-400"],
  title: "Two imported notes with hidden Unicode are blocked; the Security panel lists live blocks",
  steps: [...kbImportBlocked, click(SECURITY), settle(2)],
  still_at: "end",
  stills: [{ after_step: kbImportBlocked.length - 1, name: "badge", annotate: { target: SECURITY, caption: "Rail badge counts the blocks awaiting review" } }],
  annotate: { target: acc("Live blocks", "sec.live"), caption: "Live blocks: Approve & retry, Dismiss, Dismiss all 2" },
});
add({
  id: "SECURITY-LIVE-ACTIONS",
  rows: ["SECURITY-127", "APPD-477", "APPD-478", "APPC-222"],
  title: "Approve & retry releases one block (audited); Dismiss keeps the other blocked",
  steps: [...kbImportBlocked, click(SECURITY), settle(2),
    click(T("button", "Approve & retry", { selector: "[data-approve]" })), settle(1),
    click(T("button", "Dismiss", { exact: true, selector: "[data-dismiss]" })), settle(1.2)],
  still_at: "end",
  stills: [{ after_step: kbImportBlocked.length + 3, name: "approved", annotate: { target: TOAST, caption: "Approve & retry: released, audited" } }],
  annotate: { target: acc("Live blocks", "sec.live"), caption: "Dismissed block stays blocked; one released this session" },
});
add({
  id: "SECURITY-LIVE-DISMISS-ALL",
  rows: ["SECURITY-129", "APPD-479", "APPC-222"],
  title: "Dismiss all N asks once more, then acknowledges every active block",
  steps: [...kbImportBlocked, click(SECURITY), settle(2),
    click(T("button", "Dismiss all", { selector: "[data-dismiss-all]" })), settle(0.8),
    click(T("button", "Dismiss all", { selector: "[data-dismiss-all]" })), settle(1.5)],
  still_at: "end",
  stills: [{ after_step: kbImportBlocked.length + 3, name: "armed", annotate: { target: T("button", "Dismiss all", { selector: "[data-dismiss-all]" }), caption: "First click arms: Confirm dismiss 2?" } }],
  annotate: { target: acc("Live blocks", "sec.live"), caption: "Both blocks dismissed, still blocked and audited" },
});

// ── Managed policy (separate run, see prerequisite) ──────────────────────────────────────────────────
const M = (o) => add({ ...o, prerequisite: MANAGED });
M({
  id: "SECURITY-MANAGED-SANDBOX",
  rows: ["SECURITY-001", "SECURITY-016", "SECURITY-090", "SECURITY-093"],
  title: "Managed policy requires isolation; with no sandbox backend exec is blocked fail-closed",
  steps: [click(SECURITY), settle(2), hover(acc("Runtime sandbox", "sec.sandbox")), settle(1)],
  still_at: "end",
  annotate: { target: acc("Runtime sandbox", "sec.sandbox"), caption: "Org requires isolation: exec blocked, fail-closed" },
});
M({
  id: "SECURITY-MANAGED-ASKSAGE",
  rows: ["SECURITY-008", "SECURITY-015", "SECURITY-030", "SECURITY-131"],
  title: "Managed AskSage-only policy: the CUI lockdown toggle is forced on, disabled, Managed by Acme Federal",
  steps: openSettingsCard("AskSage gov gateway"),
  still_at: "end",
  annotate: { target: T("checkbox", "CUI lockdown - Only AskSage (CUI-authorized) and local DGX enclave services. Direct providers are hidden in the model picker.", { selector: "#asksageOnly" }), caption: "Managed by Acme Federal: gov-gateway-only routing enforced" },
});
M({
  id: "SECURITY-MANAGED-NETWORK",
  rows: ["SECURITY-063", "SECURITY-060", "SECURITY-030"],
  title: "Managed egress allow-list: Allow all websites is locked, the curated whitelist is enforced",
  steps: [...openSettingsCard("Network Whitelist"), hover(T("checkbox", "Allow all websites + local LAN - reach any site + your local network without asking.", { selector: "#wlAllowAll" })), settle(1)],
  still_at: "end",
  annotate: { target: T("checkbox", "Allow all websites + local LAN - reach any site + your local network without asking.", { selector: "#wlAllowAll" }), caption: "Allow all locked by policy: contact your Support Desk" },
});
M({
  id: "SECURITY-MANAGED-PROFILE",
  rows: ["SECURITY-008", "SECURITY-010"],
  title: "Managed attribution: Profile shows Managed by Acme Federal and refuses an off-domain email",
  steps: [...openSettingsCard("Profile"), type(T("textbox", "Email", { selector: "#setEmail" }), "ada@example.com"), settle(0.6), click(T("button", "Save", { exact: true, selector: "#saveUsername" })), settle(1.2)],
  still_at: "end",
  stills: [{ after_step: 5, name: "managed", annotate: { target: T("note", "Managed by", { selector: "[data-sec=\"profile\"] .set-note" }), caption: "Profile: Managed by Acme Federal (@acme.example)" } }],
  annotate: { target: T("textbox", "Email", { selector: "#setEmail" }), caption: "Off-domain email refused under the managed domain list" },
});
M({
  id: "SECURITY-MANAGED-ATTACH",
  rows: ["SECURITY-021"],
  title: "Managed attachments off: the prompt bar has no + button",
  steps: [hover(INPUT), settle(1)],
  still_at: "end",
  annotate: { target: T("group", "Composer tools", { selector: "#composerTools" }), caption: "Attachments off by policy: no + on the prompt bar" },
});
M({
  id: "SECURITY-MANAGED-MCP",
  rows: ["SECURITY-022"],
  title: "Managed MCP catalog replaces the community list in Settings Quick connect",
  steps: openSettingsCard("Quick connect"),
  still_at: "end",
  annotate: { target: T("button", "Quick connect"), caption: "Quick connect lists only the org's MCP servers" },
});
M({
  id: "SECURITY-MANAGED-RELAY",
  rows: ["SECURITY-024"],
  title: "Managed browserRelay off: the Chrome browser relay card says the organization switched it off",
  steps: openSettingsCard("Chrome browser relay"),
  still_at: "end",
  annotate: { target: T("button", "Chrome browser relay"), caption: "Browser relay switched off by the organization" },
});
M({
  id: "SECURITY-MANAGED-COLLAB",
  rows: ["SECURITY-027", "SECURITY-030"],
  title: "Managed collab allowServe false: Host the relay here is disabled, Managed by Acme Federal",
  steps: [click(T("button", "Share session (live)", { selector: "#railShare" })), settle(2), click(T("button", "Host the relay here", { selector: "[data-sec=\"sec-serve\"] summary" })), settle(1.2)],
  still_at: "end",
  annotate: { target: T("checkbox", "Host the relay on this device", { selector: "#shareServeToggle" }), caption: "Relay hosting disabled: Managed by Acme Federal" },
});
M({
  id: "SECURITY-MANAGED-JOBS",
  rows: ["SECURITY-025"],
  title: "Managed jobs allowExternalWake false: the wake switch is pinned off",
  steps: [key("Control+K"), settle(0.8), type(PALETTE, "Scheduled jobs"), settle(0.6), key("Enter"), waitFor(T("dialog", "Scheduled jobs"), 10), settle(1.5)],
  still_at: "end",
  annotate: { target: T("checkbox", "Run armed jobs while LUCID is closed"), caption: "Your organization keeps scheduled jobs in-app" },
});
M({
  id: "SECURITY-MANAGED-FLEET",
  rows: ["SECURITY-026"],
  title: "Managed fleet.maxLanes 1: a second lane is refused",
  steps: [settle(1), click(T("button", "Agent", { exact: true })), settle(1.5), click(T("button", "Spawn")), waitFor(T("textbox", "Prompt this agent"), 60), settle(2),
    click(T("button", "Agent", { exact: true })), settle(1.5), click(T("button", "Spawn")), settle(2)],
  still_at: "end",
  annotate: { target: TOAST_ALERT, caption: "Lane cap: the org allows one Fleet lane" },
});

writeFileSync(OUT, JSON.stringify({ version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries: e }, null, 2) + "\n");
console.log(e.length, "entries");
