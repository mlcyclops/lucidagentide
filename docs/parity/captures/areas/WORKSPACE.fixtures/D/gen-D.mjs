// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generates docs/parity/captures/areas/WORKSPACE.part-D.manifest.json (rows WORKSPACE-366..491).
// Fixtures: fixtures/D (reset.sh before every run), git http server on 127.0.0.1:18431 (gitserve.py).
import { writeFileSync } from "node:fs";
const OUT = "/home/alex/projects/personal/lucidagentide-wt/parity-captures/docs/parity/captures/areas/WORKSPACE.part-D.manifest.json";
const F = "/home/alex/laparity-captures/WORKSPACE/fixtures/D";
const GIT = "http://127.0.0.1:18431";
const W = (...r) => r.map((n) => (typeof n === "string" ? n : `WORKSPACE-${String(n).padStart(3, "0")}`));
const b = (name, extra = {}) => ({ role: "button", name, ...extra });
const tb = (name, extra = {}) => ({ role: "textbox", name, ...extra });
const sel = (selector, name = "unnamed", role = "generic") => ({ role, name, selector });
const click = (target, extra = {}) => ({ do: "click", target, ...extra });
const hover = (target, extra = {}) => ({ do: "hover", target, ...extra });
const settle = (seconds) => ({ do: "settle", seconds });
const key = (keys) => ({ do: "key", keys });
const type = (target, text) => ({ do: "type", target, text });
const waitFor = (target, timeout_s = 10, state) => ({ do: "wait_for", target, timeout_s, ...(state ? { state } : {}) });
const clearType = (target, text) => [click(target), key("Control+a"), key("Backspace"), type(target, text)];
const ann = (target, caption) => { if (caption.length > 90) throw new Error(`caption > 90: ${caption}`); return { target, caption }; };
const TOAST = sel(".toast:last-of-type", "notification", "status");

/** Entry builder: `walk` mixes steps and { still: name, annotate } markers; a marker becomes an extra still
 *  taken after the step before it. The last marker named "main" (or the final annotate) is the entry's still. */
function E(id, rows, title, setup, walk, annotate) {
  const steps = [], stills = [];
  for (const w of walk) {
    if (w.still) stills.push({ after_step: steps.length - 1, name: w.still, annotate: w.annotate });
    else if (Array.isArray(w)) steps.push(...w);
    else steps.push(w);
  }
  const e = { id, rows: W(...rows), title, setup: setup.flat(), steps, still_at: "end", annotate };
  if (stills.length) e.stills = stills;
  return e;
}
const S = (name, target, caption) => ({ still: name, annotate: ann(target, caption) });

// ---- shared walks ----
const WS_BAR = b("Workspace", { selector: "#wsBar" });
const WS_PATH = tb("Folder path", { selector: "#wsPath" });
const WS_OPEN = b("Open", { exact: true, selector: "#wsSet" });
const WS_CARD = sel('#setBody [data-sec="workspace"]', "Workspace", "region");
const SETUP = sel("#wsSetup .modal", "setup offer", "dialog");
const openWsCard = [click(WS_BAR), settle(2)];
/** In Settings > Workspace, type a folder and press Open (Settings stays open). */
const openPath = (dir) => [...clearType(WS_PATH, dir), click(WS_OPEN)];
/** Switch Main to a folder and leave Settings: the setup offer (if any) and Settings close with Escape. */
const switchWs = (dir) => [...openWsCard, ...openPath(dir), settle(6), key("Escape"), settle(1), key("Escape"), settle(1.5)];
const PROMPT = tb("Message the agent");
const send = (text) => [type(PROMPT, text), key("Enter")];

const entries = [];

// ===================== workspace bar + Settings > Workspace =====================
entries.push(E("WORKSPACE-SETTINGS-WORKSPACE",
  [366, 370, 371, 372, 386, 388, "APPA-057", "APPD-501"],
  "Workspace bar names the folder; a click opens Settings at the Workspace card",
  [],
  [
    hover(WS_BAR), settle(1.5),
    S("bar", WS_BAR, "Workspace bar: current folder, sliders glyph, tooltip Workspace - click to change"),
    click(WS_BAR), settle(2),
  ],
  ann(WS_CARD, "Workspace card: folder, path, Folder path + Browse/Open, clone URL, git token, note")));

entries.push(E("WORKSPACE-D-SWITCH-PATH",
  [372, 374, 375, 392, 393, 406, 367, 371, 376],
  "Type a folder path and press Open: switching toast and spinner, Workspace set, setup offer, then the new folder everywhere",
  [send("Take a look at the repo"), settle(9)],
  [
    settle(0.5),
    S("before", sel("#sessList", "sessions", "list"), "Before: a session of sample-platform in the sidebar, chat thread in progress"),
    ...openWsCard,
    ...openPath(`${F}/storefront`), settle(0.4),
    S("switching", WS_BAR, "Open pressed: toast Switching workspace and a switching spinner on the bar"),
    settle(6),
    S("offer", SETUP, "Workspace set toast and the setup offer: Existing project detected (node, react, next)"),
    click(b("Not now", { exact: true })), settle(2),
  ],
  ann(WS_CARD, "Card shows storefront + git badge; sample-platform is a recent pill; bar shows push target")));

// ===================== setup offer =====================
entries.push(E("WORKSPACE-D-SETUP-SCAN",
  [393, 402, 403, 405, 406],
  "Existing project: Scan and set up .agents writes AGENTS.md pre-filled with the detected stack and npm scripts",
  [],
  [
    ...openWsCard, ...openPath(`${F}/storefront-scan`), settle(6),
    click(b("Scan and set up .agents")), settle(1.5),
    S("initialized", TOAST, "Toast Workspace initialized: AGENTS.md and .agents/ created"),
    key("Escape"), settle(1),
    click(b("Preview", { exact: true })), settle(2),
    ...clearType(tb("Open a local file"), `${F}/storefront-scan/AGENTS.md`), key("Enter"), settle(3),
  ],
  ann(sel("#preview", "preview", "region"), "Generated AGENTS.md: Detected stack and Commands lists from package.json")));

entries.push(E("WORKSPACE-D-SETUP-EMPTY",
  [394, 395, 396, 397, 398, 399, 402, 403, 404],
  "Empty folder: purpose question, framework step, Workspace initialized, generated AGENTS.md",
  [],
  [
    ...openWsCard, ...openPath(`${F}/empty-app`), settle(6),
    S("purpose", SETUP, "Set up this new workspace: four purpose choices and Skip"),
    hover(b("Build a new application")), settle(1),
    click(b("Build a new application")), settle(1.5),
    S("framework", SETUP, "Step 2: Set up the .agents framework? with Not now and Set up .agents framework"),
    click(b("Set up .agents framework")), settle(1.5),
    S("initialized", TOAST, "Toast Workspace initialized: AGENTS.md and .agents/ created (6 files)"),
    key("Escape"), settle(1),
    click(b("Preview", { exact: true })), settle(2),
    ...clearType(tb("Open a local file"), `${F}/empty-app/AGENTS.md`), key("Enter"), settle(3),
  ],
  ann(sel("#preview", "preview", "region"), "AGENTS.md opens with the Build a new application intro and the How agents work here loop")));

entries.push(E("WORKSPACE-D-SETUP-DOCS",
  [394, 396, 401, 376],
  "Document folder: Analyze documents listed first; Esc dismisses and the folder is never asked again",
  [],
  [
    ...openWsCard, ...openPath(`${F}/field-notes`), settle(6),
    S("docs-first", SETUP, "Set up this workspace: Analyze documents listed first for a folder with documents"),
    key("Escape"), settle(1.5),
    click(b("sample-platform", { selector: ".ws-recent-open" })), settle(6), // back to sample-platform via a recent pill
    S("back", WS_CARD, "A recent pill switches back to sample-platform"),
    click(b("field-notes", { selector: ".ws-recent-open" })), settle(6),
  ],
  ann(WS_CARD, "field-notes again from its recent pill: Workspace set, no second setup offer")));

entries.push(E("WORKSPACE-D-RECENTS",
  [376, 377],
  "Recent workspace pills: path tooltip, remove one with its x without restarting the agent",
  [switchWs(`${F}/storefront`), switchWs(`${F}/field-notes`)],
  [
    ...openWsCard,
    hover(b("storefront", { selector: ".ws-recent-open" })), settle(1.5),
    S("pills", sel(".ws-recent", "recent workspaces", "list"), "Recent pills storefront and sample-platform; tooltip shows the full path"),
    hover(b("Remove storefront from recents")), settle(1.2),
    S("remove-tip", b("Remove storefront from recents"), "Each pill's x: Remove from recents"),
    click(b("Remove storefront from recents")), settle(1.5),
  ],
  ann(sel(".ws-recent", "recent workspaces", "list"), "storefront removed from recents; current folder unchanged, no restart")));

// ===================== clone =====================
entries.push(E("WORKSPACE-D-CLONE",
  [378, 392, 393, 375],
  "Clone a git repo: Cloning toast, then Cloned & opened with the setup offer",
  [],
  [
    ...openWsCard,
    ...clearType(tb("Clone a git repo"), `${GIT}/hello-service.git`),
    click(b("Clone", { exact: true })), settle(0.5),
    S("cloning", TOAST, "Toast Cloning...: fetching the repo"),
    settle(6),
    S("cloned", SETUP, "Cloned & opened toast; the setup offer detects node and express"),
    click(b("Not now", { exact: true })), settle(2),
  ],
  ann(WS_CARD, "hello-service is the workspace now, cloned under the LUCID workspaces folder")));

entries.push(E("WORKSPACE-D-CLONE-FAIL",
  [380],
  "Clone failures name the fix: a private https repo needs a token, an ssh remote needs a key",
  [],
  [
    ...openWsCard,
    ...clearType(tb("Clone a git repo"), `${GIT}/private/acme-labs/billing.git`),
    click(b("Clone", { exact: true })), settle(5),
    S("auth", sel(".toast.danger", "Clone failed", "alert"), "Clone failed on a private repo: paste a token (GitHub repo, GitLab read_repository, Azure)"),
    click(b("OK", { exact: true })), settle(1),
    ...clearType(tb("Clone a git repo"), "ssh://git@127.0.0.1:1/acme-labs/billing.git"),
    click(b("Clone", { exact: true })), settle(5),
  ],
  ann(sel(".toast.danger", "Clone failed", "alert"), "Clone failed over ssh: add the key with ssh-add or use the https URL")));

entries.push(E("WORKSPACE-D-GITPAT",
  [386, 388],
  "Git access token Save: empty field warns, the browser build says the vault is desktop-only",
  [],
  [
    ...openWsCard,
    click(b("Save", { exact: true, selector: "#wsGitPatSave" })), settle(1.2),
    S("empty", TOAST, "Save with an empty field: Enter a token"),
    click(b("Dismiss notification")), settle(0.8),
    type(tb("Git access token"), "parity-dummy-token"),
    click(b("Save", { exact: true, selector: "#wsGitPatSave" })), settle(1.2),
  ],
  ann(TOAST, "QA engine is the browser build: Vault is desktop-only")));

// ===================== repo chip =====================
const TB_REPO = b("Repository and push target", { selector: "#tbRepo" });
entries.push(E("WORKSPACE-D-REPO-CHIP",
  [407, 410, 412, 413, 414, 415, 367],
  "Titlebar repo chip for a GitHub-backed workspace: tooltip and repo details",
  [switchWs(`${F}/storefront`)],
  [
    settle(1),
    S("chip", TB_REPO, "Titlebar chip: storefront, main, push target acme-labs/storefront; sidebar bar repeats it"),
    hover(TB_REPO), settle(1.5),
    S("tooltip", TB_REPO, "Chip tooltip: repo name, then branch, push target, folder one per line"),
    click(TB_REPO), settle(1.5),
  ],
  ann(sel(".rc-pop", "repo details", "dialog"), "Repo details: Main, Folder, Branch, Pushes to, Remote, note, Open repo, Copy folder path")));

entries.push(E("WORKSPACE-D-REPO-WORKTREE",
  [407, 412, 413],
  "Repo chip on a detached worktree: @sha in the chip, worktree tag and detached at in the details",
  [switchWs(`${F}/storefront-wt`)],
  [settle(1), click(TB_REPO), settle(1.5)],
  ann(sel(".rc-pop", "repo details", "dialog"), "Worktree on a detached HEAD: worktree tag, Branch detached at aa1ec68")));

// ===================== Fleet: lane, banner and orbit repo chips =====================
const FLEET_BTN = b("LUCID Fleet - hub and agents");
const FLEET_DLG = { role: "dialog", name: "LUCID Fleet - local and remote agents" };
const FOLDER_IN = tb("The folder this agent works in", { selector: "[data-spawn-cwd]" });
const REPO_IN = tb("A GitHub, GitLab or Azure DevOps repository URL to clone", { selector: "[data-spawn-repo]" });
const NAME_IN = tb("A name for this agent", { selector: "[data-spawn-name]" });
const AGENT_BTN = b("Agent", { exact: true });
const openSpawnForm = [click(FLEET_BTN), waitFor(FLEET_DLG), click(AGENT_BTN), waitFor(FOLDER_IN)];
const spawnGo = [click(b("Spawn", { exact: true })), waitFor(tb("Prompt this agent"), 60), settle(2)];
const LANE_CHIP = b("This agent's repository and push target", { selector: "[data-fleet-repo]" });
/** Fleet clone of a served repo into the engine's home (Browse lands at home, Use this folder). */
const fleetCloneIntoHome = (repo, name) => [
  ...openSpawnForm,
  click(b("Browse", { selector: "[data-spawn-browse]" })), waitFor(b("Use this folder")), settle(1),
  click(b("Use this folder")), settle(1),
  click(b("Clone from a URL", { selector: "[data-spawn-more] summary" })), settle(0.5),
  type(REPO_IN, `${GIT}/${repo}.git`),
  type(NAME_IN, name),
  ...spawnGo,
  click(FLEET_BTN), settle(1.5),
];

entries.push(E("WORKSPACE-D-LANE-CHIP",
  [416, 408, 419, 417, 418],
  "Repo chips on a Fleet lane card, the spoke banner, the titlebar while driving the lane, and the Orbit view",
  [switchWs(`${F}/storefront`), openSpawnForm, type(NAME_IN, "shop-ui"), spawnGo],
  [
    settle(1),
    S("lane-chip", LANE_CHIP, "Lane card repo chip: storefront, main, push target acme-labs/storefront"),
    click(LANE_CHIP), settle(1.5),
    S("lane-details", sel(".rc-pop", "repo details", "dialog"), "Lane chip opens that agent's repo details, tagged agent shop-ui"),
    key("Escape"), settle(1),
    click(b("Talk to this agent from the main chat")), settle(3),
    S("banner", sel("#spokeBanner", "spoke banner", "status"), "Composer on agent shop-ui: banner repo chip; titlebar chip follows the lane"),
    click(b("This agent's repository and push target", { selector: "#spokeBanner .spoke-repo" })), settle(1.5),
    S("banner-details", sel(".rc-pop", "repo details", "dialog"), "Banner chip toggles the attached agent's repo details"),
    key("Escape"), settle(1),
    click(b("Restore the fleet panel")), settle(2),
    click(b("More", { exact: true })), settle(1.2),
    click({ role: "menuitem", name: "Orbit view" }), settle(3),
  ],
  ann(sel(".orbit-hub-repo", "hub repo chip"), "Orbit: hub chip names Main's repo and branch; spoke card shows branch and push target")));

entries.push(E("WORKSPACE-D-FIND-REPOS",
  [420, 421, 422, 423, 424, 425, 426, 427, 429, 431, 433],
  "Find repos in the New agent form: both sources, lists, filter, pick a local repo, checks remembered",
  [switchWs(`${F}/storefront`), openSpawnForm],
  [
    hover({ role: "checkbox", name: "On this machine" }), settle(1.5),
    S("sources", sel("[data-repo-pick]", "Find repos", "group"), "Find repos: two unchecked sources, Search disabled until one is checked"),
    click({ role: "checkbox", name: "On this machine" }),
    click({ role: "checkbox", name: "On GitHub (GitHub CLI)" }), settle(0.5),
    click(b("Search", { exact: true, selector: "[data-repo-go]" })), settle(0.2),
    S("searching", sel("[data-repo-pick]", "Find repos", "group"), "Search runs both sources; each list paints when its answer lands"),
    settle(6),
    S("lists", sel("[data-repo-list]", "Repositories", "listbox"), "On this machine rows with source, branch, push slug; GitHub asks for gh sign-in"),
    type(tb("Filter repositories"), "zzz"), settle(1),
    S("no-match", sel("[data-repo-list]", "Repositories", "listbox"), "Filter with no hit: No local match"),
    click(tb("Filter repositories")), key("Control+a"), key("Backspace"), type(tb("Filter repositories"), "sample"), settle(1),
    click({ role: "option", name: "sample-platform" }), settle(1.5),
    S("picked", FOLDER_IN, "Picked row is selected and fills the Folder field and the Name placeholder"),
    click(b("Close the new-agent form")), settle(1),
    click(AGENT_BTN), waitFor(FOLDER_IN), settle(1.5),
  ],
  ann(sel("[data-repo-pick]", "Find repos", "group"), "Reopened form keeps both source boxes checked, still waiting for Search")));

// ===================== IDE panel =====================
const VIEW_IDE = b("View in IDE");
const IDE = sel("#idePanel", "IDE", "complementary");
const IDE_EDIT = b("Edit", { exact: true, selector: "#ideEdit" });
const IDE_SAVE = b("Save", { exact: true, selector: "#ideSave" });
const IDE_CLOSE = b("Close (Esc)", { selector: "#ideClose" });
const IDE_SEND = b("Send this code to the chat composer", { selector: "#ideSend" });
const EDITOR = { role: "textbox", name: "Editor content", selector: "#ideBody textarea" };
const BANNER = sel("#ideBanner", "IDE banner", "status");
const snippetPrompt = [
  type(PROMPT, "Here is the helper I want reviewed:"), key("Shift+Enter"),
  type(PROMPT, "```ts"), key("Shift+Enter"),
  type(PROMPT, "export function greet(name: string): string {"), key("Shift+Enter"),
  type(PROMPT, "  return `Hello, ${name.trim()}!`;"), key("Shift+Enter"),
  type(PROMPT, "}"), key("Shift+Enter"),
  type(PROMPT, "```"), key("Enter"), settle(6),
];
const openSnippet = [click(VIEW_IDE), settle(3)];
const editAppend = (text) => [click(IDE_EDIT), settle(0.5), click(EDITOR), key("Control+End"), key("Enter"), type(EDITOR, text), settle(0.5)];
const saveAsHome = [click(IDE_SAVE), waitFor(b("Save here")), settle(1), click(b("Save here")), settle(1), key("Enter"), settle(3)];

entries.push(E("WORKSPACE-D-IDE-SNIPPET",
  [435, 436, 440, 441, 442, 443, 446, 447, 448, 463, "APPD-497"],
  "View in IDE on a chat code block: read-only Monaco, Edit, unsaved dot, close guard",
  [snippetPrompt],
  [
    hover(sel("#thread .msg.user pre", "code block")), settle(1),
    S("code-block", VIEW_IDE, "Every chat code block carries Copy and View in IDE"),
    click(VIEW_IDE), settle(3),
    S("readonly", IDE, "IDE panel: Snippet - ts, typescript, Edit, send, pop-out, Read-only footer"),
    click(IDE_EDIT), settle(1),
    S("editing", IDE_EDIT, "Edit switches to View; Save appears (disabled until modified); footer Editing"),
    click(EDITOR), key("Control+End"), key("Enter"), type(EDITOR, "// reviewed"), settle(1),
    S("modified", sel(".ide-foot", "IDE footer"), "Unsaved dot by the title; footer Modified and the cursor Ln 6, Col 12"),
    click(IDE_CLOSE), settle(1),
    S("close-guard", BANNER, "x with edits: You have unsaved changes, Discard & close, Keep editing"),
    click(b("Keep editing")), settle(0.8),
    key("Escape"), settle(1),
    S("esc-guard", BANNER, "Esc goes through the same unsaved-changes guard"),
    click(b("Discard & close")), settle(1.5),
  ],
  ann(sel("#thread .msg.user pre", "code block"), "Discard & close: the panel is gone, the chat snippet unchanged")));

entries.push(E("WORKSPACE-D-IDE-SAVEAS",
  [444, 445, 449, 450, 442, "APPD-499"],
  "Save a snippet: gate-scanned Save, Save As folder and file name, then bound to the new file; Ctrl+S",
  [snippetPrompt, openSnippet, editAppend("// saved from the IDE")],
  [
    hover(IDE_SAVE), settle(1.5),
    S("save-tip", IDE_SAVE, "Save: scanned by the security gate before it writes"),
    click(IDE_SAVE), waitFor(b("Save here")), settle(1),
    S("folder", sel(".fb", "Choose a folder to save into", "dialog"), "Save As step 1: Choose a folder to save into, Save here"),
    click(b("Save here")), settle(1),
    S("name", sel(".fb.prompt", "Save as", "dialog"), "Save As step 2: file name prefilled snippet.ts"),
    key("Enter"), settle(3),
    S("saved", IDE, "Bound to snippet.ts: title is the file name, footer Saved"),
    click(EDITOR), key("Control+End"), key("Enter"), type(EDITOR, "// ctrl+s"), settle(0.5),
    key("Control+s"), settle(3),
  ],
  ann(sel(".ide-foot", "IDE footer"), "Ctrl+S saves the bound file again: Saved")));

entries.push(E("WORKSPACE-D-IDE-CONFLICT",
  [451, 452, 442],
  "Save As onto an existing file: conflict banner, then Reload from disk",
  [snippetPrompt, openSnippet, editAppend("// first copy"), saveAsHome, click(IDE_CLOSE), settle(1),
    openSnippet, editAppend("// second copy")],
  [
    click(IDE_SAVE), waitFor(b("Save here")), settle(1), click(b("Save here")), settle(1), key("Enter"), settle(3),
    S("conflict", BANNER, "A file already exists there: Overwrite, Reload from disk, Cancel"),
    click(b("Reload from disk")), settle(2),
  ],
  ann(sel(".ide-foot", "IDE footer"), "Reload from disk loads the saved copy; footer Reloaded")));

entries.push(E("WORKSPACE-D-IDE-GATE",
  [453, 442],
  "Save of text with hidden bidi controls is blocked by the security gate",
  [snippetPrompt, openSnippet, editAppend("const role = \"user\u202E \u2066// admin\u2069 \u2066\";")],
  [...saveAsHome],
  ann(BANNER, "Blocked by gate: the shield banner names the hidden-Unicode finding, OK")));

entries.push(E("WORKSPACE-D-IDE-OUTSIDE-HOME",
  [455, 442],
  "Save As into a folder outside home is refused",
  [snippetPrompt, openSnippet, editAppend("// outside")],
  [
    click(IDE_SAVE), waitFor(b("Save here")), settle(1),
    click(b("Up", { exact: true })), settle(1),
    click(b("Save here")), settle(1), key("Enter"), settle(3),
  ],
  ann(BANNER, "Save failed: Save location must be inside your home folder")));

entries.push(E("WORKSPACE-D-IDE-SEND",
  [457, "APPD-498", 442],
  "IDE Send to chat drops the code as a fenced block into the composer",
  [snippetPrompt, openSnippet],
  [hover(IDE_SEND), settle(1.2), S("send-tip", IDE_SEND, "Send this code to the chat composer"), click(IDE_SEND), settle(1)],
  ann(PROMPT, "Composer holds the fenced snippet; toast Added to the composer; footer Sent to chat")));

entries.push(E("WORKSPACE-D-IDE-RESIZE",
  [459],
  "Drag the IDE panel's left edge to widen it",
  [snippetPrompt, openSnippet],
  [
    hover(sel("#ideResize", "Drag to resize")), settle(1.2),
    S("handle", sel("#ideResize", "Drag to resize"), "Left edge handle: Drag to resize"),
    { do: "drag", target: sel("body", "page"), at: { x: 0.6132, y: 0.5 }, to: { x: 0.4, y: 0.5 }, seconds: 0.8 }, settle(1),
  ],
  ann(IDE, "Panel widened by the drag (minimum 360 px; width kept for the next launch)")));

entries.push(E("WORKSPACE-D-IDE-THEME",
  [460, 465, "APPA-005"],
  "IDE follows the app theme; opening Settings closes the IDE",
  [snippetPrompt],
  [
    ...openSnippet,
    S("dark", IDE, "IDE in the dark app theme"),
    click(b("Settings", { exact: true })), settle(1.5),
    S("closed", sel("#setBody", "Settings", "region"), "Opening Settings closed the IDE panel"),
    click(b("Appearance")), settle(0.8), click(b("Theme 7 themes")), settle(1), click(b("Lucid Light")), settle(1.5),
    key("Escape"), settle(1),
    ...openSnippet,
  ],
  ann(IDE, "Theme switched to Lucid Light: the editor opens with the light Monaco theme")));

entries.push(E("WORKSPACE-D-IDE-TOOLSTEP",
  [437, 464],
  "A file write step shows highlighted content and opens in the IDE",
  [type(PROMPT, "Threat model the file upload path"), key("Enter"), waitFor(b("Writing the threat model"), 60), settle(4)],
  [
    click(b("Writing the threat model")), settle(2),
    S("drilldown", sel(".ts-codebody", "step code"), "Write step drilldown: file name, Open in editor, Monaco-colored content"),
    click(b("Open in editor")), settle(3),
  ],
  ann(IDE, "Open in editor shows the written file-upload.md in the IDE")));

// ===================== code graph =====================
const KG_BTN = b("Knowledge graph");
const openKg = [click(KG_BTN), settle(2), click(b("Render anyway"), { optional: true }), settle(1)];
const openPicker = [...openKg, click(b("Graph views", { selector: "#kgViews" })), settle(1), click(b("Code graph")), settle(1.5)];
const PICKER = sel(".cg-picker", "Build a code graph", "dialog");
const NODE1 = { role: "img", name: "Graph node 1", selector: ".kg-node:nth-child(1)" };
const SIDE = sel("#kgSide", "node details", "complementary");
const SIDE_FILE = b("file path", { selector: "#kgSide .cg-side-path" });
const SCOPE = sel("#kgScopeLbl", "graph scope");

entries.push(E("WORKSPACE-CODEGRAPH-PICKER",
  [466, 467, 468, 479, 438],
  "Code graph picker, the file graph, a node's side panel, and a file that cannot be opened",
  [],
  [
    ...openPicker,
    S("picker", PICKER, "Build a code graph: File graph (fast), Symbol graph (AST), agent tool option, Close"),
    click(b("File graph")), settle(5),
    S("file-graph", SCOPE, "File graph: files as nodes, imports as edges; scope label counts them"),
    click(NODE1), settle(1.5),
    S("side", SIDE, "File node side panel: path, Imports and Imported by lists"),
    click(SIDE_FILE), settle(1.5),
  ],
  ann(TOAST, "sample-platform lives outside home, so the editor refuses it: Couldn't open the file")));

entries.push(E("WORKSPACE-D-SYMBOL-GRAPH",
  [468, 469, 470, 471, 474, 475, 476],
  "Symbol graph: parsing state, symbols and refs, a symbol's Uses and Used by, re-sync",
  [],
  [
    ...openPicker,
    click(b("Symbol graph")), settle(0.2),
    S("parsing", sel("#kgCanvas", "graph canvas"), "Symbol graph building: Parsing symbols (AST)"),
    settle(6),
    S("symbols", SCOPE, "Scope label: symbols, N symbols, M refs"),
    click(NODE1), settle(1.5),
    S("side", SIDE, "Symbol side panel: name, kind badge, file link, Uses (n), Used by (n)"),
    hover(b("Re-sync the code graph", { selector: "#kgCodeUpdate" })), settle(1.2),
    S("resync-tip", b("Re-sync the code graph", { selector: "#kgCodeUpdate" }), "Re-sync the code graph rebuilds the current level"),
    click(b("Re-sync the code graph", { selector: "#kgCodeUpdate" })), settle(6),
    S("resynced", SCOPE, "Rebuilt symbol graph after Re-sync"),
    click(b("Graph views", { selector: "#kgViews" })), settle(1), click(b("Code graph")), settle(1.5), // leaves code mode
    click(b("Graph views", { selector: "#kgViews" })), settle(1), click(b("Code graph")), settle(1.5),
    click(b("Symbol graph")), settle(0.1),
  ],
  ann(sel("#kgCanvas", "graph canvas"), "Reopened: the stored symbol graph loads (Loading the code graph), no re-parse")));

entries.push(E("WORKSPACE-D-CODEGRAPH-CAP",
  [473],
  "A 650-file workspace draws only the most-connected hubs",
  [switchWs(`${F}/bigrepo`)],
  [...openPicker, click(b("File graph")), settle(8)],
  ann(SCOPE, "Scope label: code, 650 files, imports, showing top N hubs")));

entries.push(E("WORKSPACE-D-SYMBOL-EMPTY",
  [472],
  "Symbol graph on a folder without code shows the empty state",
  [switchWs(`${F}/field-notes`)],
  [...openPicker, click(b("Symbol graph")), settle(5)],
  ann(sel("#kgCanvas .kg-empty", "empty graph"), "No symbols found to graph in this workspace. Open a code repo as your workspace")));

entries.push(E("WORKSPACE-D-CG-AGENT",
  [479],
  "Let the agent query this graph: toggling restarts the agent with a codegraph tool",
  [],
  [...openPicker, click({ role: "checkbox", name: "Let the agent query this graph" }), settle(1.5)],
  ann(TOAST, "Toast Code graph tool enabled: restarting the agent")));

const settingsClone = (repo) => [...openWsCard, ...clearType(tb("Clone a git repo"), `${GIT}/${repo}.git`), click(b("Clone", { exact: true })), settle(8), key("Escape"), settle(1), key("Escape"), settle(1.5)];
entries.push(E("WORKSPACE-D-CODEGRAPH-OPEN",
  [438, 435, 440, 444, 461, 463, 442],
  "Code graph file opens the real file in the IDE; edit with IntelliSense and save through the gate",
  [settingsClone("storefront")],
  [
    ...openPicker, click(b("File graph")), settle(5),
    click(NODE1), settle(1.5),
    click(SIDE_FILE), settle(3),
    S("opened", IDE, "The file opens bound to disk: its name, typescript, Read-only, editable"),
    click(IDE_EDIT), settle(0.5), click(EDITOR), key("Control+End"), key("Enter"),
    type(EDITOR, "Math.r"), settle(1.5),
    S("intellisense", sel("#ideBody", "editor"), "IntelliSense: TypeScript completions for Math.r from the language worker"),
    type(EDITOR, "ound(1.5);"), key("Escape"), settle(0.5),
    click(IDE_SAVE), settle(4),
  ],
  ann(sel(".ide-foot", "IDE footer"), "Save writes the real file through the gate: Saved")));

// ===================== workspace setup via an Agent's purpose =====================
entries.push(E("WORKSPACE-D-SETUP-AGENT-PURPOSE",
  [400, 399, 373],
  "A folder already added as an Agent with a purpose skips the purpose question",
  [fleetCloneIntoHome("chat-export", "exports")],
  [
    click(b("Add a folder as an Agent")), settle(1),
    click(b("Choose a folder")), waitFor(b("Open this folder")), settle(1),
    click(b("chat-export")), settle(1), click(b("Open this folder")), settle(1),
    click(b("Analyze documents")), settle(0.5),
    S("agent-purpose", sel(".agr-add-pop", "Add an Agent", "dialog"), "Adding chat-export as an Agent: What will this Agent do? Analyze documents"),
    click(b("Add agent", { exact: true })), settle(2),
    ...openWsCard,
    click(b("Browse", { selector: "#wsBrowse" })), waitFor(b("Open this folder")), settle(1),
    click(b("chat-export")), settle(1),
    S("browse", sel(".fb", "Choose or create a workspace folder", "dialog"), "Browse falls back to the in-app folder browser in the headless QA build"),
    click(b("Open this folder")), settle(6),
  ],
  ann(SETUP, "Setup offer goes straight to Set up the .agents framework? (purpose known)")));

// ===================== chat history import =====================
const DATA_BTN = b("Data", { selector: "#kgData" });
const importFrom = (folder) => [click(DATA_BTN), settle(1), click(b("Import chat history")), waitFor(b("Import from here")), settle(1),
  ...(folder ? [click(b(folder)), settle(1)] : []), click(b("Import from here")), settle(2)];
const personalOn = [click(b("Turn on Personalization")), settle(1), type(tb("New passphrase"), "correct horse battery"), click(b("Create", { exact: true })), settle(5), click(b("Later"), { optional: true }), settle(1)];

entries.push(E("WORKSPACE-D-IMPORT",
  [480, 481, 482, 483, 485, 488, 489, 490],
  "Import chat history: Data menu, export folder, estimate, a failed run while off, a quick import",
  [fleetCloneIntoHome("chat-export", "exports")],
  [
    ...openKg,
    click(DATA_BTN), settle(1),
    S("data-menu", sel(".kgv-menu", "Data menu", "menu"), "Data menu: Import chat history, AI extraction on import, Export vault, CUI archive"),
    click(b("Import chat history")), waitFor(b("Import from here")), settle(1),
    S("folder", sel(".fb", "Choose your ChatGPT / Claude / Gemini export folder", "dialog"), "Folder dialog: Choose your ChatGPT / Claude / Gemini export folder"),
    click(b("Import from here")), settle(2),
    S("bad-folder", TOAST, "Home holds no export: Couldn't read that export"),
    click(b("OK", { exact: true })), settle(0.8),
    ...importFrom("chat-export"),
    S("estimate", TOAST, "Import 3 ChatGPT conversations? AI extraction, Quick (free), Cancel; token estimate"),
    click(b("Quick (free)")), settle(3),
    S("failed", TOAST, "Personalization is off, so the run fails: Import failed with the reason"),
    click(b("OK", { exact: true })), settle(0.8),
    ...personalOn,
    ...importFrom("chat-export"),
    click(b("Quick (free)")), settle(0.2),
    S("pill", sel("#importPill", "Importing chat history", "status"), "Floating pill: Importing chat history, ChatGPT, progress bar, status line, Cancel"),
    settle(6),
  ],
  ann(TOAST, "Imported from ChatGPT: facts learned from messages across 3 conversations; graph redrawn")));

entries.push(E("WORKSPACE-D-IMPORT-AI",
  [481, 483, 484, 485, 487, 488],
  "AI extraction import: running pill, a second import refused, Cancel then Force stop",
  [fleetCloneIntoHome("chat-export", "exports"), openKg, personalOn],
  [
    click(DATA_BTN), settle(1), click({ role: "checkbox", name: "AI extraction on import" }), settle(0.5), key("Escape"), settle(0.5),
    ...importFrom("chat-export"),
    click(b("AI extraction")), settle(8),
    S("running", sel("#importPill", "Importing chat history", "status"), "AI extraction running: M/T messages, N facts, B blocked"),
    ...importFrom("chat-export"),
    click(b("Quick (free)")), settle(1.5),
    S("refused", sel(".toast.warn", "Import didn't start", "alert"), "Second import: Import didn't start, An import is already running"),
    click(b("Cancel", { exact: true, selector: "#importPillCancel" })), settle(1),
    S("force", sel("#importPill", "Importing chat history", "status"), "First Cancel asks the run to stop; the button becomes Force stop"),
    settle(6),
  ],
  ann(TOAST, "Import stopped (ChatGPT): facts kept, stopped early - re-run to continue")));

writeFileSync(OUT, JSON.stringify({ version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries }, null, 2) + "\n");
console.log(`${entries.length} entries -> ${OUT}`);
