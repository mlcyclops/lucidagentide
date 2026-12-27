// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Generates docs/parity/captures/areas/WORKSPACE.part-C.manifest.json (rows WORKSPACE-232..365).
// Run: node docs/parity/captures/areas/WORKSPACE.fixtures/part-C/gen_manifest.mjs
// ponytail: F is fixed because WORKSPACE-FOLDER-BROWSER clicks its path segments (home, alex, laparity-captures,
// WORKSPACE, fixtures) one by one; moving the fixtures means editing those five clicks too.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
const OUT = join(import.meta.dirname, "..", "..", "WORKSPACE.part-C.manifest.json");
const F = "/home/alex/laparity-captures/WORKSPACE/fixtures";
const W = (...r) => r.map((n) => `WORKSPACE-${String(n).padStart(3, "0")}`);
const b = (name, extra = {}) => ({ role: "button", name, ...extra });
const tb = (name, extra = {}) => ({ role: "textbox", name, ...extra });
const click = (target, optional) => ({ do: "click", target, ...(optional ? { optional: true } : {}) });
const hover = (target) => ({ do: "hover", target });
const settle = (seconds) => ({ do: "settle", seconds });
const key = (keys) => ({ do: "key", keys });
const type = (target, text) => ({ do: "type", target, text });
const waitFor = (target, timeout_s = 10, state) => ({ do: "wait_for", target, timeout_s, ...(state ? { state } : {}) });
const clearType = (target, text) => [click(target), key("Control+a"), key("Backspace"), type(target, text)];
const ann = (target, caption) => ({ target, caption });

const FLEET_BTN = b("LUCID Fleet - hub and agents");
const FLEET_DLG = { role: "dialog", name: "LUCID Fleet - local and remote agents" };
const FOLDER_IN = tb("The folder this agent works in", { selector: "[data-spawn-cwd]" });
const REPO_IN = tb("A GitHub, GitLab or Azure DevOps repository URL to clone", { selector: "[data-spawn-repo]" });
const CHANGES = b("Review and commit this agent's changes");
const DLG_COMMIT = b("Commit", { exact: true, nth: 0 });
const PANEL_COMMIT = b("Commit", { exact: true, nth: 1, selector: ".gitai [data-gitai-commit]" });
const DRAFT = b("Draft with AI");
const MSG = tb("Commit message", { selector: ".gitai [data-gitai-msg]" });
const PANEL = { role: "generic", name: "commit panel", selector: ".popover .gitai" };

const openSpawnForm = [click(FLEET_BTN), waitFor(FLEET_DLG), click(b("Agent", { exact: true })), waitFor(FOLDER_IN)];
/** Spawn a grid agent in `dir` through the real form, wait for its card's Changes button. */
const spawnIn = (dir, name) => [
  ...openSpawnForm,
  ...clearType(FOLDER_IN, dir),
  type(tb("A name for this agent", { selector: "[data-spawn-name]" }), name),
  click(b("Spawn", { exact: true })),
  waitFor(CHANGES, 60),
  settle(2),
];
const openWsCard = [click(b("Workspace", { selector: "#wsBar" })), settle(2)];
const WS_PATH = tb("e.g. ~/projects/my-app", { selector: "#wsPath" });
/** Switch Main's workspace by typing the path into Settings > Workspace and pressing Open. */
const switchWs = (dir) => [
  ...openWsCard,
  ...clearType(WS_PATH, dir),
  click(b("Open", { exact: true, selector: "#wsSet" })),
  settle(6),
  key("Escape"),
  settle(1.5),
];

const entries = [];

// ---- commit panel: staged files + failing pre-commit hook ----
entries.push({
  id: "WORKSPACE-COMMIT-HOOK",
  rows: W(232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 243, 244, 252, 253, 254, 255, 263, 264, 269, 271),
  title: "Agent commit panel from the card's Changes button: staged files, hooks line, Draft with AI, hook rejection",
  setup: spawnIn(`${F}/commit-hook`, "Commit QA"),
  steps: [
    hover(CHANGES), // 0
    settle(1.5), // 1
    click(CHANGES), // 2
    waitFor(DLG_COMMIT, 15), // 3
    settle(2.5), // 4
    click(DLG_COMMIT), // 5
    settle(2.5), // 6
    hover(DRAFT), // 7
    settle(1.5), // 8
    type(MSG, "Trim names, add a farewell"), // 9
    settle(1), // 10
    click(DRAFT), // 11
    settle(8), // 12
    click(PANEL_COMMIT), // 13
    settle(6), // 14
    click(MSG), // 15 focus inside the panel so Esc goes to it
    key("Escape"), // 16
    settle(1.5), // 17
    click(DLG_COMMIT), // 18 reopen
    settle(3), // 19
    click(DLG_COMMIT), // 20 the opener again closes it
    settle(1.5), // 21
    click(DLG_COMMIT), // 22 reopen
    settle(3), // 23
    click({ role: "generic", name: "Notes", selector: ".dnr-panel .dnr-hint" }), // 24 click outside the panel
    settle(1.5), // 25
  ],
  still_at: 14,
  annotate: ann(PANEL, "Commit refused by the pre-commit hook: note plus the hook's last 200 lines"),
  stills: [
    { after_step: 1, name: "changes-tip", annotate: ann(CHANGES, "Agent card Changes button (git icon) with its tooltip") },
    { after_step: 4, name: "review", annotate: ann(DLG_COMMIT, "Review changes dialog footer: Commit opens the commit panel") },
    { after_step: 5, name: "loading", annotate: ann(PANEL, "Commit panel opens over the dialog, reading the staged files") },
    { after_step: 6, name: "open", annotate: ann(PANEL, "Commit panel: branch, 3 staged files, hooks it runs, message box, Draft and Commit") },
    { after_step: 8, name: "draft-tip", annotate: ann(DRAFT, "Draft with AI tooltip: it only fills the box, nothing is committed") },
    { after_step: 10, name: "typed", annotate: ann(MSG, "Typing in the panel (incl. c) starts no note in the dialog behind it") },
    { after_step: 11, name: "drafting", annotate: ann(PANEL, "Drafting from the staged diff: buttons disabled while it runs") },
    { after_step: 12, name: "drafted", annotate: ann(MSG, "Draft filled the box and focused it; nothing committed, read-before-commit note") },
    { after_step: 13, name: "committing", annotate: ann(PANEL, "Committing: your hooks run first, buttons disabled") },
    { after_step: 17, name: "esc", annotate: ann(DLG_COMMIT, "Esc closed only the commit panel; Review changes stays, focus back on Commit") },
    { after_step: 19, name: "reopen", annotate: ann(PANEL, "Reopened: last hook failure and the attempted message are remembered") },
    { after_step: 21, name: "toggle", annotate: ann(DLG_COMMIT, "Pressing Commit again closed the panel (one panel at a time)") },
    { after_step: 25, name: "outside", annotate: ann(DLG_COMMIT, "A click outside the commit panel closed it") },
  ],
});

// ---- commit panel: nothing staged, no hooks ----
entries.push({
  id: "WORKSPACE-COMMIT-EMPTY",
  rows: W(242, 244),
  title: "Commit panel on an agent with nothing staged and no hooks",
  setup: spawnIn(`${F}/commit-clean`, "Clean QA"),
  steps: [click(CHANGES), waitFor(DLG_COMMIT, 15), settle(2), click(DLG_COMMIT), settle(3)],
  still_at: "end",
  annotate: ann(PANEL, "Nothing is staged: Draft and Commit disabled; no commit hooks to run"),
});

// ---- commit panel: 205 staged files, truncated draft, commit success ----
entries.push({
  id: "WORKSPACE-COMMIT-MANY",
  rows: W(241, 243, 244, 255, 256, 263, 265),
  title: "Commit panel with 205 staged files: and N more, truncated-diff draft, commit success",
  setup: spawnIn(`${F}/commit-many`, "Many QA"),
  steps: [
    click(CHANGES), // 0
    waitFor(DLG_COMMIT, 15), // 1
    settle(2), // 2
    click(DLG_COMMIT), // 3
    settle(4), // 4
    { do: "scroll", dy: 20000, container: { role: "list", name: "staged files", selector: ".gitai [data-gitai-files]" } }, // 5
    settle(1), // 6
    click(DRAFT), // 7
    settle(10), // 8
    click(PANEL_COMMIT), // 9
    settle(8), // 10
  ],
  still_at: "end",
  annotate: ann(PANEL, "Commit succeeded: Committed <sha>, message cleared, staged list refreshed"),
  stills: [
    { after_step: 4, name: "open", annotate: ann(PANEL, "205 staged files: the panel lists the first 200") },
    { after_step: 6, name: "more", annotate: ann(PANEL, "The list ends with: and 5 more") },
    { after_step: 8, name: "truncated", annotate: ann(PANEL, "Draft note: drafted from the first 40,000 characters of the diff") },
  ],
});

// ---- grid spawn form: repo URL field, live hint per provider, token row, invalid URL, Cloning ----
const repoHint = { role: "generic", name: "repo hint", selector: ".fleet-spawn-card [data-spawn-repo-note]" };
const spawnCard = { role: "generic", name: "New agent form", selector: ".fleet-spawn-card" };
entries.push({
  id: "WORKSPACE-SPAWN-REPO-URL",
  rows: W(309, 310, 311, 312, 313, 314, 315, 317),
  title: "Fleet New agent form: Clone from a URL with live hints per provider, token row, invalid URL, Cloning",
  setup: openSpawnForm,
  steps: [
    click(b("Clone from a URL", { selector: ".fleet-spawn-card [data-spawn-more] summary" })), // 0
    settle(1), // 1
    type(REPO_IN, "https://github.com/acme/widgets.git"), // 2
    settle(1.5), // 3
    ...clearType(REPO_IN, "https://gitlab.com/acme/platform/api.git"), // 4-7
    settle(1.5), // 8
    ...clearType(REPO_IN, "https://dev.azure.com/acme/platform/_git/api"), // 9-12
    settle(1.5), // 13
    ...clearType(REPO_IN, "https://bitbucket.org/acme/api.git"), // 14-17
    settle(1.5), // 18
    ...clearType(REPO_IN, "git@github.com:acme/widgets.git"), // 19-22
    settle(1.5), // 23
    ...clearType(REPO_IN, "ssh://git@git.example.org:2222/platform/api.git"), // 24-27
    settle(1.5), // 28
    ...clearType(REPO_IN, "C:\\repos\\widgets"), // 29-32
    settle(1.5), // 33
    click(b("Spawn", { exact: true })), // 34
    settle(1.5), // 35
    ...clearType(REPO_IN, "https://127.0.0.1:9/acme/offline.git"), // 36-39
    settle(1), // 40
    click(b("Spawn", { exact: true })), // 41
  ],
  still_at: "end",
  annotate: ann(b("Cloning", { selector: ".fleet-spawn-card [data-spawn-go]" }), "Spawn with a repo URL reads Cloning while the clone runs"),
  stills: [
    { after_step: 1, name: "field", annotate: ann(REPO_IN, "Repo URL field (optional) with its https / git@ placeholder") },
    { after_step: 3, name: "github", annotate: ann(spawnCard, "GitHub URL: live hint, Clone into, token row, Remember disabled (no vault)") },
    { after_step: 8, name: "gitlab", annotate: ann(repoHint, "GitLab hint: token needs read_repository") },
    { after_step: 13, name: "azure", annotate: ann(repoHint, "Azure DevOps hint: token needs Code (Read)") },
    { after_step: 18, name: "bitbucket", annotate: ann(repoHint, "Bitbucket hint: app password") },
    { after_step: 23, name: "ssh", annotate: ann(spawnCard, "ssh remote: no token needed, token row hidden") },
    { after_step: 28, name: "ssh-url", annotate: ann(repoHint, "ssh:// URL on a self-hosted server is read as a Git remote") },
    { after_step: 33, name: "windows-path", annotate: ann(repoHint, "A Windows path never reads as a remote: Not a repo URL") },
    { after_step: 35, name: "submit-error", annotate: ann({ role: "generic", name: "spawn error", selector: ".fleet-spawn-card [data-spawn-err]" }, "Spawn with a non-URL: That is not a repo URL") },
  ],
});

// ---- orbit spawn panel repo url ----
const ORBIT_REPO = tb("repo url", { selector: "[data-spawnp-repo]" });
entries.push({
  id: "WORKSPACE-ORBIT-REPO-URL",
  rows: W(318),
  title: "Orbit view New agent panel: repo url with live hint, token row, ssh hides it",
  setup: [click(FLEET_BTN), waitFor(FLEET_DLG), click(b("More", { exact: true })), settle(1), click({ role: "menuitem", name: "Orbit view" }), settle(2)],
  steps: [
    click(b("Agent", { exact: true })), // 0
    settle(1), // 1
    click(b("Clone from a URL", { selector: ".orbit-spawn-more summary" })), // 2
    settle(0.6), // 3
    type(ORBIT_REPO, "https://github.com/acme/widgets.git"), // 4
    settle(1.5), // 5
    ...clearType(ORBIT_REPO, "git@github.com:acme/widgets.git"), // 6-9
    settle(1.5), // 10
  ],
  still_at: "end",
  annotate: ann({ role: "generic", name: "orbit repo hint", selector: "[data-spawnp-repo-note]" }, "Orbit panel, ssh remote: no token needed, token row hidden"),
  stills: [
    { after_step: 5, name: "https", annotate: ann({ role: "generic", name: "orbit spawn panel", selector: "[data-orbit-panel-body]" }, "Orbit New agent: repo url hint, clone into, token row, Remember disabled without a vault") },
  ],
});

// ---- in-app folder browser (carried over and extended) ----
const FB = { role: "dialog", name: "Choose or create a workspace folder" };
entries.push({
  id: "WORKSPACE-FOLDER-BROWSER",
  rows: [...W(321, 322, 323, 324, 325, 326, 327, 328, 329, 330, 332), "APPD-041"],
  title: "In-app folder browser from Browse: home, Up to /, git badges, empty folder, Cancel",
  setup: [],
  steps: [
    ...openWsCard, // 0-1
    click(b("Browse", { selector: "#wsBrowse" })), // 2
    waitFor(b("Home", { exact: true }), 10), // 3
    settle(1.5), // 4
    click(b("Up", { exact: true })), // 5
    settle(1), // 6
    click(b("Up", { exact: true })), // 7
    settle(1), // 8
    click(b("Up", { exact: true })), // 9
    settle(1.5), // 10
    click(b("home", { exact: true })), // 11
    settle(1), // 12
    click(b("alex", { exact: true })), // 13
    settle(1), // 14
    click(b("laparity-captures", { exact: true })), // 15
    settle(1), // 16
    click(b("WORKSPACE", { exact: true })), // 17
    settle(1), // 18
    click(b("fixtures", { exact: true })), // 19
    settle(1), // 20
    click(b("browse", { exact: true })), // 21
    settle(1.5), // 22
    click(b("empty", { exact: true })), // 23
    settle(1.5), // 24
    click(b("Home", { exact: true })), // 25
    settle(1.5), // 26
    click(b("Cancel", { exact: true })), // 27
    settle(1.5), // 28
  ],
  still_at: 4,
  annotate: ann(FB, "In-app folder browser opens at home: Up, Home, path bar, subfolders, Open hint"),
  stills: [
    { after_step: 10, name: "root", annotate: ann(b("Up", { exact: true }), "Up past home reaches / where Up is disabled") },
    { after_step: 20, name: "repos", annotate: ann(FB, "Click a folder to go in; git repos carry a git badge") },
    { after_step: 22, name: "browse", annotate: ann(FB, "Only subfolders, alphabetical; the .hidden-cache dot folder is not listed") },
    { after_step: 24, name: "empty", annotate: ann(FB, "Empty state: No subfolders here.") },
    { after_step: 26, name: "home", annotate: ann(b("Home", { exact: true }), "Home jumps back to the home folder") },
  ],
});

// ---- reports panel repositories (carried over and extended) ----
const RP_ADD = tb("Add a repo: local path or https:// clone URL", { selector: "#rpRepoAdd" });
const RP_REPOS = { role: "generic", name: "Repositories", selector: "#rpRepos" };
entries.push({
  id: "WORKSPACE-REPORTS-REPOS",
  rows: [...W(334, 335, 336, 337, 338, 339, 340, 341, 342, 343), "APPC-395", "APPC-396", "APPC-397", "APPC-398", "APPC-399", "APPC-400"],
  title: "Reports panel Repositories: list, PRs checkbox, add repo, sort, collapse",
  setup: [],
  steps: [
    click(b("Engineering Reports")), // 0
    settle(3), // 1
    hover({ role: "generic", name: "PRs", selector: ".rp-repo .rp-repo-pr" }), // 2
    settle(1.5), // 3
    type(RP_ADD, `${F}/no-such-repo`), // 4
    key("Enter"), // 5
    settle(2), // 6
    ...clearType(RP_ADD, `${F}/sample-api`), // 7-10
    click(b("Add", { exact: true, selector: "#rpRepoAddBtn" })), // 11
    settle(3), // 12
    hover({ role: "generic", name: "PRs", selector: ".rp-repo .rp-repo-pr", nth: 0 }), // 13
    settle(1.5), // 14
    click({ role: "combobox", name: "Sort order", selector: "#rpRepoSort" }), // 15
    key("ArrowDown"), // 16
    key("Enter"), // 17
    settle(1.5), // 18
    click({ role: "button", name: "Repositories", selector: "#rpReposH" }), // 19
    settle(1.5), // 20
  ],
  still_at: 1,
  annotate: ann(RP_REPOS, "Repositories: workspace pre-ticked, local only (no remote), sort, add, fetch first"),
  stills: [
    { after_step: 0, name: "loading", annotate: ann(RP_REPOS, "Repositories while the list loads") },
    { after_step: 3, name: "pr-tip", annotate: ann({ role: "generic", name: "PRs", selector: ".rp-repo .rp-repo-pr" }, "PRs off with the reason: no remote configured") },
    { after_step: 6, name: "add-bad", annotate: ann({ role: "generic", name: "toast", selector: ".toast" }, "Adding a missing path: Could not add repo, That path does not exist.") },
    { after_step: 12, name: "added", annotate: ann(RP_REPOS, "Repo added: tracked, auto-ticked, shows its GitHub remote") },
    { after_step: 14, name: "pr-gh", annotate: ann({ role: "generic", name: "PRs", selector: ".rp-repo .rp-repo-pr" }, "GitHub remote without gh sign-in: run gh auth login to enable PRs") },
    { after_step: 18, name: "sort-name", annotate: ann({ role: "combobox", name: "Sort order", selector: "#rpRepoSort" }, "Sort select switched to Name") },
  ],
});

// ---- repo identity: titlebar chip, tooltip, details, sidebar repo line ----
const TB_REPO = b("Repository and push target", { selector: "#tbRepo" });
const RC_POP = { role: "generic", name: "repo details", selector: ".rc-pop" };
entries.push({
  id: "WORKSPACE-REPO-CHIP",
  rows: [...W(348, 349, 350, 351, 352, 353, 354, 355), "APPA-017", "APPD-346", "APPA-057"],
  title: "Titlebar repo chip for a GitHub repo: tooltip, details card, sidebar repo line, activity source",
  setup: switchWs(`${F}/sample-api`),
  steps: [
    settle(2), // 0
    hover(TB_REPO), // 1
    settle(1.5), // 2
    click(TB_REPO), // 3
    settle(1.5), // 4
    hover(b("Open acme/sample-api")), // 5
    settle(1.2), // 6
    key("Escape"), // 7
    settle(1), // 8
    type(tb("Message the agent"), "[script pci-checkout] Ship a PCI-safe checkout microservice"), // 9
    key("Enter"), // 10
    settle(25), // 11
    click(TB_REPO), // 12
    settle(1.5), // 13
  ],
  still_at: 0,
  annotate: ann(TB_REPO, "Titlebar repo chip: repo, branch, push target acme/sample-api; sidebar shows the repo line"),
  stills: [
    { after_step: 0, name: "sidebar", annotate: ann(b("Workspace", { selector: "#wsBar" }), "Sidebar workspace bar: git icon, branch and push target") },
    { after_step: 2, name: "tooltip", annotate: ann(TB_REPO, "Repo chip tooltip: folder, branch, pushes to, web URL, source") },
    { after_step: 4, name: "details", annotate: ann(RC_POP, "Repo details: Folder, Branch, Pushes to GitHub acme/sample-api, Remote, Main") },
    { after_step: 6, name: "open", annotate: ann(b("Open acme/sample-api"), "Open acme/sample-api and Copy folder path buttons") },
    { after_step: 13, name: "activity", annotate: ann(RC_POP, "After the agent changed files: Known from the files this session changed") },
  ],
});

// ---- repo picker: On this machine + On GitHub without sign-in ----
entries.push({
  id: "WORKSPACE-REPO-PICKER",
  rows: W(357, 360),
  title: "New agent repo picker: On this machine list and On GitHub sign-in state",
  setup: [...switchWs(`${F}/sample-api`), ...openSpawnForm],
  steps: [
    click({ role: "checkbox", name: "On this machine" }), // 0
    click({ role: "checkbox", name: "On GitHub (GitHub CLI)" }), // 1
    click(b("Search", { exact: true })), // 2
    settle(6), // 3
    hover({ role: "option", name: "sample-api" }), // 4
    settle(1.5), // 5
  ],
  still_at: 3,
  annotate: ann({ role: "listbox", name: "Repositories" }, "On this machine lists checkouts with branch and push slug; On GitHub asks for sign-in"),
  stills: [
    { after_step: 5, name: "row-tip", annotate: ann({ role: "option", name: "sample-api" }, "Repo row tooltip: path, branch, pushes to GitHub acme/sample-api") },
  ],
});

// ---- .env import scan (git token slots) and temporary write refused in a synced folder ----
const VENV = { role: "generic", name: "Import from .env card", selector: "[data-venv-out]" };
entries.push({
  id: "WORKSPACE-VAULTENV-SYNCED",
  rows: [...W(320, 364), "APPD-338"],
  title: "Import from .env in a Dropbox-synced workspace: git token slots per host, temporary write refused",
  setup: switchWs(`${F}/Dropbox/synced-app`),
  steps: [
    click(b("Settings")), // 0
    settle(1.2), // 1
    type({ role: "searchbox", name: "Search settings" }, "Import from .env"), // 2
    settle(0.8), // 3
    key("Enter"), // 4
    settle(1.5), // 5
    click(b("Scan .env", { exact: true })), // 6
    settle(2.5), // 7
    click(b("Write .env temporarily", { selector: "[data-venv-out] details.wl-auth summary" })), // 8
    settle(0.8), // 9
    click(b("Write now", { exact: true })), // 10
    settle(2), // 11
  ],
  still_at: 7,
  annotate: ann(VENV, "GITHUB_TOKEN, GITLAB_TOKEN, AZURE_DEVOPS_EXT_PAT map to per-host git token slots"),
  stills: [
    { after_step: 11, name: "synced-refused", annotate: ann({ role: "generic", name: "toast", selector: ".toast" }, "Write now refused: this folder is synced by a cloud client") },
  ],
});

writeFileSync(OUT, `${JSON.stringify({ version: 1, defaults: { width: 1440, height: 900, fps: 30, theme: "dark", fixed_time: "2026-01-15T10:00:00Z" }, entries }, null, 2)}\n`);
console.log(`${entries.length} entries -> ${OUT}`);
