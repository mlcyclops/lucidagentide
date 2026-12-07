// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/worktree_settings.ts - P-WTSETUP.1 (ADR-0787): the "Agent worktrees" disclosure inside the Settings
// "Workspace" card (collapsed by default: advanced controls, UX checklist item 9) and the setup chip on a Fleet card.
//
// The disclosure, per repository LUCID knows (the workspace, the recent ones, any repository with a running agent):
//   Setup commands      the user's own commands for each new agent worktree, one per line, and the per-command
//                       timeout. Saving them is the approval.
//   From the repository the repository's .lucid/worktree-setup.json list, with Approve (the exact list, by its
//                       hash) or Revoke. An unapproved or changed list blocks the whole setup.
//   Worktrees           every <repo>.lucid-worktrees/* worktree: branch, ahead/behind the main checkout's branch,
//                       changed files, the agent in it, its setup state (Retry, Log); Remove (confirmed, warns on
//                       unmerged commits and changed files), Force remove when git refuses, Prune stale entries.
// The Fleet card chip (fleet_grid.ts): "setup 1/2" while it runs, "setup failed" (click: Retry) or "setup needs
// approval" (click: a menu whose Open Settings lands on this disclosure, open). Hidden when the setup finished or never
// ran.
//
// app.ts workspaceSection() paints the disclosure through worktreeDisclosureHtml() (from what this module last fetched,
// so a Workspace card repaint never loses it) and calls hydrateWorktreeSettings() from hydrateSettings(); this module
// fetches /api/worktrees (UI token, worktree_routes.ts) and swaps the disclosure in place, keeping its open state.
// Every string from the engine, the repository or git reaches the DOM through esc() or textContent.

import { authHeaders, type LaneSetupSummary } from "./bridge.ts";
import { el } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { popover, setTip, showToast } from "./ui.ts";
import type { RepoView, WorktreeRowView } from "../worktree_routes.ts";

/** The Settings card that holds the disclosure (settings_nav.ts). */
const HOST_SEC = "workspace";
const TITLE = "Agent worktrees";
/** The one place the surface says what a worktree is (UX checklist item 9: jargon explained in the surface). */
const EXPLAIN = "An agent that works on its own can get a worktree: a separate folder of this repository on its own branch, so its edits never touch yours. Choose what runs in each new one, and review or remove them here.";

const POLL_MS = 1500;
const IDLE_POLL_MS = 8000;
const NO_ANSWER = "The engine did not answer. Try again in a moment.";

/** `canForce`: a refused Remove that Force remove can still do. */
type Reply<T> = { ok: true; data: T } | { ok: false; error: string; canForce: boolean };

/** One call to a worktree route: `{ ok: true, data }`, or the refusal's words. */
async function call<T>(path: string, body?: unknown): Promise<Reply<T>> {
  try {
    const res = await fetch(path, body === undefined
      ? { cache: "no-store", headers: authHeaders() }
      : { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    const j: unknown = await res.json();
    const data = j && typeof j === "object" && "ok" in j && j.ok === true && "data" in j && j.data && typeof j.data === "object" ? j.data : null;
    if (!data) {
      const error = j && typeof j === "object" && "error" in j && typeof j.error === "string" ? j.error : NO_ANSWER;
      return { ok: false, error, canForce: false };
    }
    if ("ok" in data && data.ok === false) {
      return { ok: false, error: "error" in data && typeof data.error === "string" ? data.error : NO_ANSWER, canForce: "canForce" in data && data.canForce === true };
    }
    // The engine's reply shape for this route (worktree_routes.ts); the JSON boundary is the engine's own.
    const typed = data as T;
    return { ok: true, data: typed };
  } catch {
    return { ok: false, error: NO_ANSWER, canForce: false };
  }
}

// ------------------------------------------------------------------------------------------- the lane chip

/** PURE: what the Fleet card's setup chip says, and its tooltip; null hides it. */
export function setupChipView(s: LaneSetupSummary | undefined): { text: string; title: string; desc: string } | null {
  if (!s || s.state === "ok") return null;
  const wait = s.holding ? " Your prompts to this agent are staged and run when it finishes, or when you choose Start anyway." : "";
  if (s.state === "running") return { text: `setup ${s.done}/${s.total}`, title: "Worktree setup is running", desc: `${s.done} of ${s.total} setup commands finished in this agent's worktree.${wait} Click for Start anyway and the log.` };
  if (s.state === "interrupted") return { text: "setup interrupted", title: "Worktree setup was interrupted", desc: `LUCID restarted while the setup was running, so it stopped partway.${s.holding ? " Your prompts to this agent are staged until a Retry succeeds, or until you choose Start anyway." : ""} Click for the options.` }; // P-PERSIST.1 (ADR-0796)
  if (s.state === "blocked") return { text: "setup needs approval", title: "Worktree setup did not run", desc: `The repository's setup commands need your approval (or a fix) in Settings, Workspace, Agent worktrees, then Retry.${s.holding ? " Your prompts to this agent are staged until then, or until you choose Start anyway." : ""} Click for the options.` };
  return { text: "setup failed", title: "Worktree setup failed", desc: `${s.reason ?? "A setup command failed"}.${s.holding ? " Your prompts to this agent are staged until a Retry succeeds, or until you choose Start anyway." : ""} Click for the options.` };
}

export function paintSetupChip(chip: HTMLElement, s: LaneSetupSummary | undefined): void {
  const v = setupChipView(s);
  chip.hidden = !v;
  if (!v || !s) return;
  if (chip.textContent !== v.text) chip.textContent = v.text;
  chip.dataset.setupState = s.state;
  setTip(chip, v.title, v.desc);
}

let openSettingsTo: (target: string) => void = () => {};

/** PURE: the chip menu's actions for a setup state. */
export function setupChipActions(s: LaneSetupSummary | undefined): ("retry" | "start" | "settings")[] {
  if (!s) return ["settings"];
  return [...(s.state === "failed" || s.state === "blocked" || s.state === "interrupted" ? ["retry" as const] : []), ...(s.holding ? ["start" as const] : []), "settings"];
}

const CHIP_ACTION_LABEL = { retry: "Retry setup", start: "Start anyway", settings: "Open Settings, Agent worktrees" } as const;

/** The deep link to this disclosure (UX checklist item 2): Settings on Workspace & profile, the Workspace card open,
 *  the disclosure open, scrolled to the top of the view and its summary focused. openSettingsTo lands on the card; the
 *  disclosure arrives with the card's hydration, so this waits for it (up to 4 s). */
export function openWorktreeSettings(): void {
  discOpen = true;
  openSettingsTo(HOST_SEC);
  const until = Date.now() + 4000;
  const land = (): void => {
    const d = disc();
    if (!d?.closest(".set-coll.open")) { if (Date.now() < until) setTimeout(land, 100); return; }
    d.open = true;
    d.scrollIntoView({ behavior: "smooth", block: "start" });
    d.querySelector<HTMLElement>("summary")?.focus({ preventScroll: true });
    void hydrateWorktreeSettings();
  };
  // After openSettingsTo's own scroll to the card (140 ms), so this scroll is the one that stays.
  setTimeout(land, 200);
}

/** The chip's click: a small menu with Retry (a failed or blocked setup), Start anyway (while prompts wait) and the
 *  Agent worktrees disclosure with the log. */
export function onSetupChipClick(laneId: string, s: LaneSetupSummary | undefined, anchor: HTMLElement): void {
  const items = setupChipActions(s).map((a) => `<div class="cfg-opt" role="menuitem" tabindex="0" data-wts-chip="${a}"><span class="nm">${CHIP_ACTION_LABEL[a]}</span></div>`).join("");
  const p = popover(anchor, `<div class="wts-chip-menu" role="menu" aria-label="Worktree setup">${items}</div>`);
  p.reposition();
  const pick = (a: string | undefined): void => {
    if (!a) return;
    p.close();
    if (a === "retry") void retrySetup(laneId);
    else if (a === "start") void startAnyway(laneId);
    else openWorktreeSettings();
  };
  const actionOf = (ev: Event): string | undefined => (ev.target instanceof Element ? ev.target.closest<HTMLElement>("[data-wts-chip]")?.dataset.wtsChip : undefined);
  p.node.addEventListener("click", (ev) => pick(actionOf(ev)));
  p.node.addEventListener("keydown", (ev) => {
    if (ev.key !== "Enter" && ev.key !== " ") return;
    ev.preventDefault();
    pick(actionOf(ev));
  });
}

async function startAnyway(laneId: string): Promise<void> {
  const r = await call<{ summary: LaneSetupSummary | null }>("/api/worktrees/setup/start-anyway", { laneId });
  if (!r.ok) showToast({ tone: "danger", title: "Prompts still wait", desc: r.error, timeout: 7000 });
  else showToast({ tone: "warn", title: "Started without a finished setup", desc: "Prompts staged for this agent run now. Its worktree may be missing what the setup installs.", timeout: 6000 });
  await hydrateWorktreeSettings(true);
}

async function retrySetup(laneId: string): Promise<void> {
  const r = await call<{ summary: LaneSetupSummary | null }>("/api/worktrees/setup/retry", { laneId });
  if (!r.ok) showToast({ tone: "danger", title: "Setup did not start", desc: r.error, timeout: 7000 });
  else if (!r.data.summary) showToast({ tone: "info", title: "Nothing to set up", desc: "This repository has no setup commands now.", timeout: 5000 });
  else if (r.data.summary.state === "blocked") showToast({ tone: "warn", title: "Setup still needs approval", desc: "Review the repository's commands in Settings, Workspace, Agent worktrees.", actions: [{ label: "Open", kind: "ok", run: openWorktreeSettings }, { label: "Later" }], timeout: 8000 });
  else showToast({ tone: "ok", title: "Setup started again", desc: "The setup commands run in the agent's worktree.", timeout: 4000 });
  await hydrateWorktreeSettings(true);
}

// ------------------------------------------------------------------------------------------- the disclosure

let repos: RepoView[] | null = null;
let loadError = "";
let selected = "";
/** The user edited the commands or the timeout and has not saved: background refreshes leave the form alone. */
let dirty = false;
/** Worktrees whose plain Remove git refused: they offer Force remove. */
const forceable = new Set<string>();
/** Open setup logs, by worktree path. */
const logs = new Map<string, string>();
let pollTimer: ReturnType<typeof setTimeout> | null = null;
let mounted = false;
/** What the disclosure last painted, so an idle refresh with nothing new leaves the DOM alone. */
let lastSig = "";
/** The disclosure's open state, kept across every repaint of it and of the Workspace card around it. Closed at first. */
let discOpen = false;

const disc = (): HTMLDetailsElement | null => document.querySelector<HTMLDetailsElement>("#setBody details[data-wts-disc]");
/** Open and on screen: the disclosure and the Workspace card around it are both open. */
const live = (): boolean => { const d = disc(); return !!d?.open && !!d.closest(".set-coll.open"); };
const current = (): RepoView | null => repos?.find((r) => r.root === selected) ?? repos?.[0] ?? null;
const plural = (n: number, one: string, many = `${one}s`): string => `${n} ${n === 1 ? one : many}`;
const slug = (p: string): string => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;

const APPROVAL_TEXT: Record<RepoView["setup"]["repo"]["approval"], { tone: "ok" | "warn" | "off"; text: string }> = {
  none: { tone: "off", text: "No commands in it." },
  approved: { tone: "ok", text: "Approved: this exact list runs in each new worktree." },
  unapproved: { tone: "warn", text: "Not approved: no setup runs until you approve this list." },
  changed: { tone: "warn", text: "Changed since you approved it: no setup runs until you approve the new list." },
  invalid: { tone: "warn", text: "The file cannot be used, so no setup runs." },
};

function setupHtml(r: RepoView): string {
  const s = r.setup;
  const repo = s.repo;
  const file = `<code>${esc(s.file)}</code>`;
  let repoBody: string;
  if (repo.approval === "invalid") repoBody = `<div class="set-note warn">${icon("shield", 12)} <span>${esc(s.file)}: ${esc(repo.error ?? "unreadable")}. Fix or delete it; nothing runs until then.</span></div>`;
  else if (!repo.commands.length) repoBody = `<div class="wts-muted">This repository has no ${file} commands.</div>`;
  else {
    const status = APPROVAL_TEXT[repo.approval];
    const buttons = repo.approval === "approved"
      ? `<button class="btn-mini" type="button" data-wts-revoke data-tip="Revoke|Stop running this list. New worktrees then get no setup until you approve again.">${icon("close", 12)} Revoke</button>`
      : `<button class="btn-mini ok" type="button" data-wts-approve="${esc(repo.hash ?? "")}" data-tip="${esc(tipValue("Approve this list", "Runs exactly these commands in each new agent worktree of this repository. Any change to the list needs your approval again."))}">${icon("check", 12)} Approve</button>`;
    repoBody = `<ol class="wts-cmds-list">${repo.commands.map((c) => `<li><code>${esc(c)}</code></li>`).join("")}</ol>
      <div class="brh-line t-${status.tone}"><span class="brh-dot"></span><span>${esc(status.text)}</span></div>
      ${repo.approval === "approved" ? "" : `<div class="set-note warn">${icon("shield", 12)} <span>These commands come from the repository, so anyone who can push to it can change them. Approve only a list you have read.</span></div>`}
      <div class="prov-row wts-acts">${buttons}</div>`;
  }
  return `<div class="wts-h">Setup commands</div>
    <textarea class="prov-key wts-cmds" id="wtsCmds" rows="3" spellcheck="false" placeholder="bun install" aria-label="Setup commands, one per line">${esc(s.commands.join("\n"))}</textarea>
    <div class="wts-row"><span class="wts-k">Timeout per command, seconds</span><input class="prov-key wts-num" id="wtsTimeout" type="number" min="5" max="3600" step="1" value="${s.timeoutSec}" aria-label="Timeout per command in seconds" /></div>
    <div class="prov-row wts-acts"><button class="btn-mini ok" type="button" data-wts-save>${icon("check", 12)} Save</button></div>
    <div class="set-note">${icon("info", 12)} <span>They run one after another in each new agent worktree, with the agent's environment, after the security gate checks each one. The first failure stops the setup; the agent keeps running and its card offers Retry.</span></div>
    <div class="wts-h">From the repository: ${file}</div>
    ${repoBody}`;
}

function setupLine(w: WorktreeRowView): string {
  const s = w.setup;
  if (!s) return "";
  const text = s.state === "running" ? `Setup running: ${s.done} of ${s.total} done${s.current ? `, now ${s.current}` : ""}`
    : s.state === "ok" ? `Setup finished: ${plural(s.total, "command")}`
    : s.state === "blocked" ? `Setup did not run: ${s.blocked ?? "needs approval"}`
    : s.state === "interrupted" ? `Setup interrupted when LUCID restarted, after ${s.done} of ${s.total}`
    : `Setup failed: ${s.failure ?? s.reason ?? "a command failed"}`;
  const tone = s.state === "ok" ? "ok" : s.state === "running" ? "off" : "warn";
  const laneId = w.lane?.id ?? "";
  const retry = (s.state === "failed" || s.state === "blocked" || s.state === "interrupted") && laneId ? `<button class="btn-mini" type="button" data-wts-retry="${esc(laneId)}">${icon("refresh", 12)} Retry</button>` : "";
  const start = s.holding && laneId ? `<button class="btn-mini" type="button" data-wts-start="${esc(laneId)}" data-tip="Start anyway|The agent's staged prompts run now, without waiting for the setup. Its worktree may be missing what the setup installs.">${icon("play", 12)} Start anyway</button>` : "";
  const logBtn = laneId ? `<button class="btn-mini" type="button" data-wts-log="${esc(laneId)}">${icon("logs", 12)} ${logs.has(w.path) ? "Hide log" : "Log"}</button>` : "";
  const waiting = s.holding ? " Its prompts are staged until the setup finishes." : "";
  return `<div class="brh-line t-${tone}"><span class="brh-dot"></span><span>${esc(text + (text.endsWith(".") ? "" : ".") + waiting)}</span></div>
    ${retry || start || logBtn ? `<div class="prov-row wts-acts">${retry}${start}${logBtn}</div>` : ""}
    ${logs.has(w.path) ? `<pre class="wts-log">${esc(logs.get(w.path) ?? "")}</pre>` : ""}`;
}

function worktreeHtml(w: WorktreeRowView, base: string | null): string {
  const chips: string[] = [];
  if (w.branch) chips.push(`<span class="wts-chip" data-tip="Branch">${esc(w.branch)}</span>`);
  if (w.ahead !== null && w.behind !== null) chips.push(`<span class="wts-chip${w.ahead > 0 ? " t-warn" : ""}" data-tip="${esc(tipValue("Against the main checkout", `Compared with ${base ?? "the main checkout's branch"}.`))}">${w.ahead} ahead, ${w.behind} behind</span>`);
  if (w.dirty !== null) chips.push(`<span class="wts-chip${w.dirty > 0 ? " t-warn" : ""}">${w.dirty > 0 ? plural(w.dirty, "changed file") : "clean"}</span>`);
  if (w.locked !== null) chips.push(`<span class="wts-chip t-warn" data-tip="${esc(tipValue("Locked", w.locked || "git keeps this worktree locked; Remove needs Force remove."))}">locked</span>`);
  if (w.stale) chips.push(`<span class="wts-chip t-warn" data-tip="Folder missing|git still lists it but the folder is gone. Prune or Remove drops the entry.">folder missing</span>`);
  chips.push(w.lane ? `<span class="wts-chip t-ok">agent: ${esc(w.lane.name)}</span>` : `<span class="wts-chip">no agent</span>`);
  const force = forceable.has(w.path) || w.locked !== null;
  return `<div class="wts-wt" data-wts-path="${esc(w.path)}">
      <div class="wts-wt-name" data-tip="${esc(tipValue(slug(w.path), w.path))}">${esc(slug(w.path))}</div>
      <div class="wts-chips">${chips.join("")}</div>
      ${setupLine(w)}
      <div class="prov-row wts-acts">
        <button class="btn-mini danger" type="button" data-wts-remove>${icon("trash", 12)} Remove</button>
        ${force ? `<button class="btn-mini danger" type="button" data-wts-force data-tip="Force remove|Unlocks it, discards uncommitted changes and deletes the folder even when git refuses. Commits on the branch are kept.">${icon("trash", 12)} Force remove</button>` : ""}
      </div>
    </div>`;
}

function body(): string {
  if (!repos) return loadError ? `<div class="set-note warn">${icon("info", 12)} <span>${esc(loadError)}</span></div>` : `<div class="set-skel"></div><div class="set-skel short"></div>`;
  const r = current();
  if (!r) return `<div class="set-note">${icon("info", 12)} <span>No git repository yet. Open a folder inside one above to set up its agent worktrees.</span></div>`;
  const picker = repos.length > 1
    ? `<div class="wts-row"><span class="wts-k">Repository</span><select class="prov-key wts-repo" data-wts-repo aria-label="Repository">${repos.map((x) => `<option value="${esc(x.root)}"${x.root === r.root ? " selected" : ""}>${esc(x.name)}</option>`).join("")}</select></div>`
    : `<div class="wts-row"><span class="wts-k">Repository</span><span class="wts-v" data-tip="${esc(tipValue(r.name, r.root))}">${esc(r.name)}</span></div>`;
  const stale = r.worktrees.filter((w) => w.stale).length;
  const list = r.error
    ? `<div class="set-note warn">${icon("info", 12)} <span>${esc(r.error)}</span></div>`
    : r.worktrees.length ? r.worktrees.map((w) => worktreeHtml(w, r.base)).join("") : `<div class="wts-muted">No agent worktrees. Start an agent with its own worktree to see it here.</div>`;
  return `${picker}${setupHtml(r)}
    <div class="wts-h">Worktrees (${r.worktrees.length})</div>
    <div class="prov-row wts-acts"><button class="btn-mini" type="button" data-wts-prune data-tip="Prune|Drops the entries git keeps for worktree folders that no longer exist.">${icon("refresh", 12)} Prune stale entries${stale ? ` (${stale})` : ""}</button></div>
    <div class="wts-wts">${list}</div>`;
}

/** The summary's status badge: what needs the user first, then the count. None until the first fetch lands. */
function badge(): string {
  const r = current();
  if (!r) return "";
  const n = r.setup.commands.length + (r.setup.repo.approval === "approved" ? r.setup.repo.commands.length : 0);
  const blocked = r.setup.repo.approval === "unapproved" || r.setup.repo.approval === "changed" || r.setup.repo.approval === "invalid";
  return `<span class="abadge${blocked ? " warn" : ""}">${blocked ? "setup needs approval" : plural(n, "setup command")} \u00b7 ${plural(r.worktrees.length, "worktree")}</span>`;
}

/** The disclosure inside the Workspace card, in the provider-accordion markup Settings already uses (`.prov-acc`):
 *  collapsed until the user opens it or a deep link does. app.ts workspaceSection() embeds it. */
export function worktreeDisclosureHtml(): string {
  return `<details class="prov-acc wts-disc" data-wts-disc${discOpen ? " open" : ""}>
    <summary>${icon("chevron", 12)}<span class="prov-acc-nm">${TITLE}</span><span class="prov-acc-badges">${badge()}</span></summary>
    <div class="prov-acc-b"><div class="set-note">${icon("info", 12)} <span>${EXPLAIN}</span></div>${body()}</div></details>`;
}

function paint(): void {
  const cur = disc();
  if (cur) cur.outerHTML = worktreeDisclosureHtml();
  schedulePoll();
}

/** Keep the list live while it is open: quickly while a setup runs, slowly otherwise (new agents' worktrees appear). */
function schedulePoll(): void {
  if (pollTimer) { clearTimeout(pollTimer); pollTimer = null; }
  if (!live()) return;
  const running = repos?.some((r) => r.worktrees.some((w) => w.setup?.state === "running")) ?? false;
  pollTimer = setTimeout(() => { pollTimer = null; void hydrateWorktreeSettings(); }, running ? POLL_MS : IDLE_POLL_MS);
}

/** Fetch the repositories and swap the disclosure in place. A background refresh never repaints over unsaved edits or
 *  a field the user is in; this module's own refreshes after an action pass `force`. */
export async function hydrateWorktreeSettings(force = false): Promise<void> {
  mount();
  const r = await call<{ repos: RepoView[] }>("/api/worktrees");
  if (r.ok) { repos = r.data.repos; loadError = ""; } else if (!repos) loadError = r.error;
  if (selected && !repos?.some((x) => x.root === selected)) selected = "";
  for (const [path, laneId] of openLogLanes()) await loadLog(path, laneId);
  const card = disc();
  // Nothing changed since the last paint (the idle refresh): leave the DOM alone so nothing under the pointer moves.
  const sig = JSON.stringify({ repos, loadError, logs: [...logs] });
  const same = sig === lastSig && !!card && !card.querySelector(".set-skel");
  if (!force && (same || dirty || (card && card.contains(document.activeElement) && document.activeElement?.matches("textarea, input, select")))) { schedulePoll(); return; }
  if (force) dirty = false;
  lastSig = sig;
  paint();
}

function openLogLanes(): [string, string][] {
  const out: [string, string][] = [];
  for (const path of logs.keys()) {
    const laneId = current()?.worktrees.find((w) => w.path === path)?.lane?.id;
    if (laneId) out.push([path, laneId]);
  }
  return out;
}

async function loadLog(path: string, laneId: string): Promise<void> {
  const r = await call<{ run: { log: { stream: string; text: string }[] } }>(`/api/worktrees/setup/log?laneId=${encodeURIComponent(laneId)}`);
  logs.set(path, r.ok ? r.data.run.log.map((l) => (l.stream === "err" ? `! ${l.text}` : l.text)).join("\n") || "(no output yet)" : r.error);
}

// ------------------------------------------------------------------------------------------- actions

async function busy(btn: HTMLButtonElement, label: string, run: () => Promise<void>): Promise<void> {
  const before = btn.innerHTML;
  btn.disabled = true;
  btn.textContent = label;
  try { await run(); } finally { if (btn.isConnected) { btn.disabled = false; btn.innerHTML = before; } }
}

async function save(btn: HTMLButtonElement): Promise<void> {
  const r = current();
  const card = disc();
  if (!r || !card) return;
  const text = card.querySelector<HTMLTextAreaElement>("#wtsCmds")?.value ?? "";
  const commands = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
  const timeoutSec = Number(card.querySelector<HTMLInputElement>("#wtsTimeout")?.value ?? "");
  await busy(btn, "Saving\u2026", async () => {
    const res = await call<{ repo: RepoView }>("/api/worktrees/setup/save", { root: r.root, commands, timeoutSec });
    if (!res.ok) { showToast({ tone: "danger", title: "Setup commands not saved", desc: res.error, timeout: 7000 }); return; }
    showToast({ tone: "ok", title: "Setup commands saved", desc: commands.length ? `${plural(commands.length, "command")} will run in each new agent worktree of ${r.name}.` : `New agent worktrees of ${r.name} get no setup commands of yours.`, timeout: 4500 });
    dirty = false;
    await hydrateWorktreeSettings(true);
  });
}

async function approve(btn: HTMLButtonElement, hash: string): Promise<void> {
  const r = current();
  if (!r) return;
  await busy(btn, "Approving\u2026", async () => {
    const res = await call<{ repo: RepoView }>("/api/worktrees/setup/approve", { root: r.root, hash });
    if (!res.ok) showToast({ tone: "danger", title: "Not approved", desc: res.error, timeout: 7000 });
    else showToast({ tone: "ok", title: "Setup commands approved", desc: `New agent worktrees of ${r.name} run them. An agent whose setup was waiting for this can Retry now.`, timeout: 5000 });
    await hydrateWorktreeSettings(true);
  });
}

async function revoke(btn: HTMLButtonElement): Promise<void> {
  const r = current();
  if (!r) return;
  await busy(btn, "Revoking\u2026", async () => {
    const res = await call<{ repo: RepoView }>("/api/worktrees/setup/revoke", { root: r.root });
    if (!res.ok) showToast({ tone: "danger", title: "Not revoked", desc: res.error, timeout: 7000 });
    await hydrateWorktreeSettings(true);
  });
}

async function prune(btn: HTMLButtonElement): Promise<void> {
  const r = current();
  if (!r) return;
  await busy(btn, "Pruning\u2026", async () => {
    const res = await call<{ pruned: string[] }>("/api/worktrees/prune", { root: r.root });
    if (!res.ok) showToast({ tone: "danger", title: "Prune failed", desc: res.error, timeout: 7000 });
    else showToast({ tone: "ok", title: res.data.pruned.length ? `Pruned ${plural(res.data.pruned.length, "stale entry", "stale entries")}` : "Nothing to prune", desc: res.data.pruned.length ? res.data.pruned.join("\n") : "Every listed worktree still has its folder.", timeout: 4500 });
    await hydrateWorktreeSettings(true);
  });
}

/** The words of the Remove dialog: what goes, what stays, what the user should know first. */
export function removeWarnings(w: WorktreeRowView, base: string | null, force: boolean): string[] {
  const out: string[] = [];
  const baseName = base ?? "the main checkout's branch";
  if (w.lane) out.push(`The agent "${w.lane.name}" works in this folder. Removing it stops that agent.`);
  if (w.branch && w.ahead !== null && w.ahead > 0) out.push(`${plural(w.ahead, "commit")} on ${w.branch} ${w.ahead === 1 ? "is" : "are"} not merged into ${baseName}. The branch is kept, so ${w.ahead === 1 ? "it is" : "they are"} not lost.`);
  else if (w.branch && w.ahead === 0) out.push(`${w.branch} has nothing ${baseName} lacks, so the branch is deleted too.`);
  if (w.dirty) out.push(force ? `${plural(w.dirty, "uncommitted change")} in it ${w.dirty === 1 ? "is" : "are"} discarded.` : `${plural(w.dirty, "uncommitted change")} in it: git refuses to remove it, and Force remove would discard ${w.dirty === 1 ? "it" : "them"}.`);
  if (w.locked !== null && !force) out.push("It is locked: git refuses to remove it; Force remove unlocks it first.");
  return out;
}

function confirmRemove(w: WorktreeRowView, r: RepoView, force: boolean): void {
  document.getElementById("wtsConfirm")?.remove();
  const warns = removeWarnings(w, r.base, force);
  const ov = el(`<div id="wtsConfirm" class="modal-ov"><div class="modal" role="dialog" aria-modal="true" aria-labelledby="wtsConfirmTitle">
      <div class="modal-icon">${icon("trash", 24)}</div>
      <h2 class="modal-title" id="wtsConfirmTitle">${force ? "Force remove this worktree?" : "Remove this worktree?"}</h2>
      <p class="modal-desc">Deletes the folder <b>${esc(slug(w.path))}</b> and its entry in git${force ? ", even where git refuses" : ""}.</p>
      ${warns.map((t) => `<div class="set-note warn wts-warn">${icon("info", 12)} <span>${esc(t)}</span></div>`).join("")}
      <div class="modal-actions">
        <button class="btn-mini" type="button" data-wts-cancel>Cancel</button>
        <button class="btn-mini danger" type="button" data-wts-confirm>${force ? "Force remove" : "Remove"}</button>
      </div></div></div>`);
  const onKey = (e: KeyboardEvent): void => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };
  const close = (): void => { document.removeEventListener("keydown", onKey, true); ov.remove(); };
  document.addEventListener("keydown", onKey, true);
  ov.addEventListener("mousedown", (e) => { if (e.target === ov) close(); });
  ov.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (t?.closest("[data-wts-cancel]")) { close(); return; }
    const go = t?.closest<HTMLButtonElement>("[data-wts-confirm]");
    if (go) void busy(go, "Removing\u2026", async () => { await remove(w, r, force); close(); });
  });
  document.body.appendChild(ov);
  ov.querySelector<HTMLElement>("[data-wts-cancel]")?.focus();
}

async function remove(w: WorktreeRowView, r: RepoView, force: boolean): Promise<void> {
  const res = await call<{ branch: string | null; branchDeleted: boolean; note: string | null; endedLane: string | null }>("/api/worktrees/remove", { root: r.root, path: w.path, force });
  if (!res.ok) {
    if (res.canForce) forceable.add(w.path);
    showToast({ tone: "danger", title: "Worktree not removed", desc: res.canForce ? `${res.error} Force remove is now offered on its row.` : res.error, timeout: 9000 });
  } else {
    forceable.delete(w.path);
    logs.delete(w.path);
    const parts = [res.data.endedLane ? `The agent "${res.data.endedLane}" was stopped.` : "", res.data.branchDeleted && res.data.branch ? `The branch ${res.data.branch} was deleted.` : "", res.data.note ? `${res.data.note.charAt(0).toUpperCase()}${res.data.note.slice(1)}` : ""].filter(Boolean);
    showToast({ tone: "ok", title: `Removed ${slug(w.path)}`, desc: parts.join(" ") || "The folder and its git entry are gone.", timeout: 6000 });
  }
  await hydrateWorktreeSettings(true);
}

async function toggleLog(btn: HTMLButtonElement, laneId: string, path: string): Promise<void> {
  if (logs.has(path)) { logs.delete(path); paint(); return; }
  await busy(btn, "Loading\u2026", async () => { await loadLog(path, laneId); });
  paint();
}

function rowOf(t: Element): { w: WorktreeRowView; r: RepoView } | null {
  const path = t.closest<HTMLElement>("[data-wts-path]")?.dataset.wtsPath;
  const r = current();
  const w = path && r ? r.worktrees.find((x) => x.path === path) : undefined;
  return w && r ? { w, r } : null;
}

/** app.ts hands over its Settings deep link once. */
export function mountWorktreeSettings(deps: { openSettingsTo: (target: string) => void }): void {
  openSettingsTo = deps.openSettingsTo;
  mount();
}

function mount(): void {
  if (mounted) return;
  mounted = true;
  document.addEventListener("input", (ev) => {
    const t = ev.target instanceof Element ? ev.target : null;
    if (t?.closest("[data-wts-disc]") && t.matches("#wtsCmds, #wtsTimeout")) dirty = true;
  });
  // The user opening or closing the disclosure (`toggle` does not bubble, so capture). A repaint that keeps the state
  // also fires it; only a change of state refreshes or stops the live refresh.
  document.addEventListener("toggle", (ev) => {
    const d = ev.target instanceof HTMLDetailsElement && ev.target.matches("[data-wts-disc]") ? ev.target : null;
    if (!d || d.open === discOpen) return;
    discOpen = d.open;
    if (discOpen) void hydrateWorktreeSettings();
    else schedulePoll();
  }, true);
  document.addEventListener("change", (ev) => {
    const t = ev.target instanceof HTMLSelectElement ? ev.target : null;
    if (!t?.matches("[data-wts-repo]")) return;
    selected = t.value;
    dirty = false;
    paint();
  });
  document.addEventListener("click", (ev) => {
    const t = ev.target instanceof Element ? ev.target : null;
    if (!t) return;
    // Opening the Workspace card with the disclosure open refreshes it and restarts the live refresh; closing the card
    // stops it (app.ts toggles `.open` in its own handler first or next).
    if (t.closest(`[data-setcard="${HOST_SEC}"]`)) { setTimeout(() => { if (live()) void hydrateWorktreeSettings(); else schedulePoll(); }, 0); return; }
    if (!t.closest("#setBody [data-wts-disc]")) return;
    const btn = t.closest<HTMLButtonElement>("button");
    if (!btn || btn.disabled) return;
    if (btn.hasAttribute("data-wts-save")) { void save(btn); return; }
    if (btn.dataset.wtsApprove !== undefined) { void approve(btn, btn.dataset.wtsApprove); return; }
    if (btn.hasAttribute("data-wts-revoke")) { void revoke(btn); return; }
    if (btn.hasAttribute("data-wts-prune")) { void prune(btn); return; }
    if (btn.dataset.wtsRetry) { void retrySetup(btn.dataset.wtsRetry); return; }
    if (btn.dataset.wtsStart) { void startAnyway(btn.dataset.wtsStart); return; }
    const row = rowOf(btn);
    if (!row) return;
    if (btn.dataset.wtsLog) { void toggleLog(btn, btn.dataset.wtsLog, row.w.path); return; }
    if (btn.hasAttribute("data-wts-remove")) { confirmRemove(row.w, row.r, false); return; }
    if (btn.hasAttribute("data-wts-force")) confirmRemove(row.w, row.r, true);
  });
}
