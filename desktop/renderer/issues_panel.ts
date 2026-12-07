// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/issues_panel.ts - P-ISSUE.1 (ADR-0784): the Issues panel, opened from the Fleet dock's More menu
// or the command palette's Issues action. A Modal-tier scrim (.goal-scrim, 200): focus moves into it, Esc closes
// it alone, and closing hands focus back to the opener.
//
// Two sources: GitHub (the workspace repo's issues and pull requests, read by the engine through the user's own
// `gh` sign-in) and Linear (issues read with a personal API key the engine keeps in its OS vault). Filters:
// assigned to me, state, Linear team, and "Has agent" (a lane the fleet still runs). A source that is not set up
// shows why, in place of the list, never as an error toast. Visible text says "agent", the Fleet's word for a lane.
//
// Start agent asks the engine to `prepare` (re-read the ticket, scan it fail-closed, fence it as untrusted, name the
// lane and branch), spawns through the existing worktree spawn path (fleet_grid.startWorktreeLane, which streams
// the first turn into the new card), then records the issue-to-lane link so the row shows the lane and Open agent
// jumps to it. The panel holds no ticket text of its own beyond what it paints, and never the Linear key after
// the Save press sends it.

import type { IssueListReply, IssueRow, IssueSource, IssueStartPlan, IssueStateFilter } from "../issue_tracker.ts";
import { authHeaders } from "./bridge.ts";
import { el } from "./dom.ts";
import type { ParallelPushResult } from "./fleet_grid.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { ToastOpts } from "./ui.ts";

export interface IssuesPanelDeps {
  /** fleet_grid.startWorktreeLane: a worktree lane whose first turn streams into its card. */
  startLane(o: { cwd: string; name: string; branch: string; prompt: () => string }): Promise<ParallelPushResult>;
  /** fleet_grid.revealFleetLane: open the Fleet and bring the lane's card into view. */
  revealLane(laneId: string): Promise<boolean>;
  toast(o: ToastOpts): unknown;
}

export interface IssueFilters { source: IssueSource; mine: boolean; state: IssueStateFilter; hasLane: boolean; team: string }
const FILTERS_KEY = "lucid.issues.filters.v1";
const DEFAULT_FILTERS: IssueFilters = { source: "github", mine: false, state: "open", hasLane: false, team: "" };

/** The saved filters, each field checked against its closed set. */
export function readIssueFilters(raw: string | null): IssueFilters {
  try {
    const o: unknown = raw ? JSON.parse(raw) : null;
    if (!o || typeof o !== "object") return { ...DEFAULT_FILTERS };
    const f = o as Partial<Record<keyof IssueFilters, unknown>>;
    return {
      source: f.source === "linear" ? "linear" : "github",
      mine: f.mine === true,
      state: f.state === "closed" || f.state === "all" ? f.state : "open",
      hasLane: f.hasLane === true,
      team: typeof f.team === "string" && /^[A-Za-z0-9-]{0,64}$/.test(f.team) ? f.team : "",
    };
  } catch { return { ...DEFAULT_FILTERS }; }
}

/** Rows the list shows: "has lane" keeps only issues whose remembered lane the fleet still runs. */
export function visibleIssueRows(rows: readonly IssueRow[], hasLane: boolean): IssueRow[] {
  return hasLane ? rows.filter((r) => r.lane?.live) : [...rows];
}

/** One row. The title takes the space and ellipsizes (rule 11); chips and the action never wrap. */
export function issueRowHtml(r: IssueRow): string {
  const kind = r.kind === "pr" ? "PR" : "Issue";
  const lane = r.lane?.live
    ? `<span class="iss-chip lane" title="${esc(`${r.lane.name} on ${r.lane.branch}`)}">Has agent</span>`
    : r.lane ? `<span class="iss-chip" title="${esc(`${r.lane.name} on ${r.lane.branch}`)}">Agent ended</span>` : "";
  const action = r.lane?.live
    ? `<button type="button" class="btn-mini iss-act" data-iss-open="${esc(r.lane.id)}">${icon("arrowRight", 12)}<span>Open agent</span></button>`
    : `<button type="button" class="btn-mini ok iss-act" data-iss-start="${esc(r.mapKey)}">${icon("bolt", 12)}<span>Start agent</span></button>`;
  return `<div class="iss-row" data-iss-row="${esc(r.mapKey)}">`
    + `<span class="iss-chip kind">${kind}</span>`
    + `<span class="iss-key">${esc(r.key)}</span>`
    + `<span class="iss-title" title="${esc(r.title)}">${esc(r.title)}</span>`
    + `<span class="iss-meta"><span class="iss-chip${r.done ? " done" : ""}">${esc(r.state)}</span>${lane}</span>`
    + action
    + `</div>`;
}

/** The note shown instead of a list: a configuration state, an empty result, or the Linear key form. */
function noteHtml(text: string, keyForm = false): string {
  const form = keyForm
    ? `<div class="iss-key-form"><input type="password" class="prov-key" id="issLinearKey" placeholder="Linear personal API key" autocomplete="off" spellcheck="false" aria-label="Linear personal API key" /><button type="button" class="btn-mini ok" id="issLinearSave">Save key</button></div>`
    : "";
  return `<div class="iss-note">${icon("info", 14)}<p>${esc(text)}</p>${form}</div>`;
}

/** The list area for one reply under the current filters. */
export function issueListHtml(reply: IssueListReply | null, f: IssueFilters): string {
  if (!reply) return noteHtml("The engine did not answer. Press Refresh to try again.");
  if (reply.status !== "ready") return noteHtml(reply.message || "This source is not available.", reply.status === "no-key");
  const rows = visibleIssueRows(reply.items, f.hasLane);
  if (!rows.length) {
    const what = reply.source === "github" ? "issues or pull requests" : "issues";
    return noteHtml(f.hasLane ? `No ${what} here have a running agent. Clear Has agent to see the rest.` : `No ${what} match these filters.`);
  }
  return rows.map(issueRowHtml).join("");
}

/** The line above the list: which repo or Linear account, and how many rows. */
function scopeText(reply: IssueListReply | null, f: IssueFilters): string {
  if (!reply || reply.status !== "ready") return f.source === "github" ? "GitHub" : "Linear";
  const n = visibleIssueRows(reply.items, f.hasLane).length;
  const count = `${n} ${n === 1 ? "item" : "items"}`;
  return reply.source === "github" ? `${reply.repo ?? "GitHub"}: ${count}` : `Linear, signed in as ${reply.viewer ?? "you"}: ${count}`;
}

type Answer<T> = { ok: true; data: T } | { ok: false; error: string };
const NO_ANSWER = "The engine did not answer. Try again in a moment.";
async function call<T>(path: string, body?: unknown): Promise<Answer<T>> {
  try {
    const res = await fetch(path, body === undefined
      ? { cache: "no-store", headers: authHeaders() }
      : { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    const j: unknown = await res.json();
    if (!j || typeof j !== "object") return { ok: false, error: NO_ANSWER };
    if ("ok" in j && j.ok === true && "data" in j) return { ok: true, data: j.data as T };
    return { ok: false, error: "error" in j && typeof j.error === "string" && j.error ? j.error : NO_ANSWER };
  } catch { return { ok: false, error: NO_ANSWER }; }
}

/** Open the Issues panel (Fleet > More > Issues, or the palette's Issues action). `opener` gets focus back on close;
 *  omitted, the element focused at open time does; null, nothing does. Already open: focus moves into it. */
export function openIssuesPanel(deps: IssuesPanelDeps, opener?: HTMLElement | null): void {
  const existing = document.querySelector<HTMLElement>(".iss-modal");
  if (existing) { existing.focus(); return; }
  const back = opener !== undefined ? opener : document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const f = readIssueFilters(localStorage.getItem(FILTERS_KEY));
  // The Modal tier (.goal-scrim, 200). While it is open, its own messages show in `#issMsg` instead of as toasts.
  const ov = el(`<div class="goal-scrim"><div class="goal-modal iss-modal" role="dialog" aria-modal="true" aria-label="Issues" tabindex="-1">
    <div class="goal-modal-h"><span class="goal-h-title">${icon("issues", 15)} Issues</span><button type="button" class="btn-mini" id="issClose">Close</button></div>
    <div class="goal-modal-sub">Start an agent on a ticket: it works on its own branch in its own copy of the repo (a worktree), and the ticket becomes its first task.</div>
    <div class="iss-bar">
      <div class="iss-tabs" role="tablist" aria-label="Issue source" data-joined>
        <button type="button" role="tab" data-iss-src="github">GitHub</button><button type="button" role="tab" data-iss-src="linear">Linear</button>
      </div>
      <label class="iss-check"><input type="checkbox" id="issMine" /><span>Assigned to me</span></label>
      <select class="prov-key iss-select" id="issState" aria-label="State"><option value="open">Open</option><option value="closed">Closed</option><option value="all">All states</option></select>
      <select class="prov-key iss-select" id="issTeam" aria-label="Linear team" hidden><option value="">All teams</option></select>
      <label class="iss-check"><input type="checkbox" id="issHasLane" /><span>Has agent</span></label>
      <button type="button" class="btn-mini iss-refresh" id="issRefresh">${icon("refresh", 12)}<span>Refresh</span></button>
    </div>
    <div class="iss-scope"><span class="iss-scope-t" id="issScope"></span><button type="button" class="btn-mini" id="issForget" hidden>Forget Linear key</button></div>
    <p class="iss-msg" id="issMsg" role="status" hidden></p>
    <div class="iss-list" id="issList" aria-live="polite"></div>
  </div></div>`);
  document.body.appendChild(ov);
  const q = <T extends HTMLElement>(sel: string): T => ov.querySelector(sel) as T;
  const list = q<HTMLElement>("#issList");
  const scope = q<HTMLElement>("#issScope");
  const mineBox = q<HTMLInputElement>("#issMine");
  const laneBox = q<HTMLInputElement>("#issHasLane");
  const stateSel = q<HTMLSelectElement>("#issState");
  const teamSel = q<HTMLSelectElement>("#issTeam");
  const forget = q<HTMLButtonElement>("#issForget");
  const msg = q<HTMLElement>("#issMsg");
  /** The panel's own message line (an empty text hides it). */
  const say = (text: string, tone: "ok" | "warn" = "warn"): void => { msg.textContent = text; msg.className = `iss-msg ${tone}`; msg.hidden = !text; };
  let reply: IssueListReply | null = null;
  let generation = 0;
  let starting = false;

  // The Fleet header can repaint while the panel is open, replacing the More button it was opened from; focus then
  // goes to the live one, so the user lands back where they started instead of on the page body.
  const backIsMore = !!back?.matches("[data-fleet-more]");
  const close = (): void => {
    ov.remove();
    window.removeEventListener("keydown", onKey, true);
    const target = back?.isConnected ? back : backIsMore ? document.querySelector<HTMLElement>("[data-fleet-more]") : null;
    target?.focus();
  };
  // Esc closes the panel alone, and only while it is the focused layer (Ask Lucid, z 250, can sit above it). Window
  // capture + stopPropagation, like the Fleet's auto-risk modal: the dock's own Escape-minimizes handler must not fire.
  const onKey = (e: KeyboardEvent): void => {
    const at = document.activeElement;
    if (e.key !== "Escape" || !ov.isConnected || (at && at !== document.body && !ov.contains(at))) return;
    e.preventDefault();
    e.stopPropagation();
    close();
  };
  window.addEventListener("keydown", onKey, true);

  const paint = (): void => {
    for (const b of ov.querySelectorAll<HTMLElement>("[data-iss-src]")) b.setAttribute("aria-selected", String(b.dataset.issSrc === f.source));
    mineBox.checked = f.mine;
    laneBox.checked = f.hasLane;
    stateSel.value = f.state;
    teamSel.hidden = f.source !== "linear" || !reply?.teams?.length;
    forget.hidden = !(f.source === "linear" && reply?.source === "linear" && reply.status !== "no-key");
    scope.textContent = scopeText(reply, f);
    list.innerHTML = issueListHtml(reply, f);
  };
  const paintTeams = (): void => {
    const teams = reply?.source === "linear" ? reply.teams ?? [] : [];
    teamSel.innerHTML = `<option value="">All teams</option>${teams.map((t) => `<option value="${esc(t.id)}">${esc(`${t.name} (${t.key})`)}</option>`).join("")}`;
    teamSel.value = teams.some((t) => t.id === f.team) ? f.team : "";
  };
  const load = async (): Promise<void> => {
    const gen = ++generation;
    localStorage.setItem(FILTERS_KEY, JSON.stringify(f));
    list.innerHTML = noteHtml(`Reading ${f.source === "github" ? "GitHub" : "Linear"}...`);
    const params = new URLSearchParams({ source: f.source, state: f.state, ...(f.mine ? { mine: "1" } : {}), ...(f.source === "linear" && f.team ? { team: f.team } : {}) });
    const r = await call<IssueListReply>(`/api/issues?${params}`);
    if (gen !== generation || !ov.isConnected) return;
    reply = r.ok ? r.data : { source: f.source, status: "error", message: r.error, items: [] };
    paintTeams();
    paint();
  };

  const start = async (mapKey: string, btn: HTMLButtonElement): Promise<void> => {
    const row = reply?.items.find((it) => it.mapKey === mapKey);
    if (!row || starting) return;
    starting = true;
    say("");
    btn.disabled = true;
    btn.lastElementChild!.textContent = "Starting...";
    const plan = await call<IssueStartPlan>("/api/issues/prepare", { source: row.source, kind: row.kind, id: row.id });
    starting = false;
    if (!plan.ok) {
      btn.disabled = false;
      btn.lastElementChild!.textContent = "Start agent";
      say(`${row.key} was not started: ${plan.error}`);
      return;
    }
    const p = plan.data;
    close();
    deps.toast({ tone: "info", title: `Starting ${p.name}`, desc: `A new agent on branch ${p.branch}, in its own copy of the repo.`, timeout: 6000 });
    const r = await deps.startLane({ cwd: p.cwd, name: p.name, branch: p.branch, prompt: () => p.prompt });
    if (!r.ok) { deps.toast({ tone: "warn", title: `${p.key} did not start`, desc: r.reason, timeout: 9000 }); return; }
    const linked = await call<{ linked: boolean }>("/api/issues/link", { mapKey: p.mapKey, laneId: r.laneId, name: r.name, branch: r.branch });
    if (!linked.ok) deps.toast({ tone: "warn", title: `${r.name} is running`, desc: `The Issues list will not show it as this issue's agent: ${linked.error}`, timeout: 9000 });
  };

  const saveKey = async (): Promise<void> => {
    const input = ov.querySelector<HTMLInputElement>("#issLinearKey");
    const key = input?.value.trim() ?? "";
    if (!input || !key) return;
    const save = ov.querySelector<HTMLButtonElement>("#issLinearSave");
    if (save) save.disabled = true;
    const r = await call<{ viewer: string }>("/api/issues/linear/key", { key });
    input.value = "";
    if (save) save.disabled = false;
    if (!r.ok) { say(`The Linear key was not saved: ${r.error}`); return; }
    say(`Linear connected as ${r.data.viewer}. The key is in the OS-encrypted vault.`, "ok");
    await load();
  };

  ov.addEventListener("mousedown", (e) => { if (e.target === ov) close(); });
  ov.addEventListener("click", (e) => {
    const t = e.target as HTMLElement;
    if (t.closest("#issClose")) { close(); return; }
    if (t.closest("#issRefresh")) { void load(); return; }
    if (t.closest("#issLinearSave")) { void saveKey(); return; }
    if (t.closest("#issForget")) {
      void call<{ forgotten: boolean }>("/api/issues/linear/forget", {}).then((r) => {
        say(r.ok ? "" : `The Linear key was not removed: ${r.error}`);
        void load();
      });
      return;
    }
    const src = t.closest<HTMLElement>("[data-iss-src]");
    if (src) {
      const next: IssueSource = src.dataset.issSrc === "linear" ? "linear" : "github";
      if (next !== f.source) { f.source = next; reply = null; void load(); }
      return;
    }
    const startBtn = t.closest<HTMLButtonElement>("[data-iss-start]");
    if (startBtn) { void start(startBtn.dataset.issStart ?? "", startBtn); return; }
    const openBtn = t.closest<HTMLElement>("[data-iss-open]");
    if (openBtn) {
      const id = openBtn.dataset.issOpen ?? "";
      close();
      void deps.revealLane(id).then((shown) => { if (!shown) deps.toast({ tone: "warn", title: "That agent is gone", desc: "The Fleet no longer has it. Start a new agent on the issue from the Issues panel.", timeout: 7000 }); });
    }
  });
  ov.addEventListener("keydown", (e) => { if (e.key === "Enter" && (e.target as HTMLElement).id === "issLinearKey") { e.preventDefault(); void saveKey(); } });
  mineBox.addEventListener("change", () => { f.mine = mineBox.checked; void load(); });
  stateSel.addEventListener("change", () => { f.state = stateSel.value === "closed" || stateSel.value === "all" ? stateSel.value : "open"; void load(); });
  teamSel.addEventListener("change", () => { f.team = teamSel.value; void load(); });
  // "Has lane" filters what is already loaded; no round trip.
  laneBox.addEventListener("change", () => { f.hasLane = laneBox.checked; localStorage.setItem(FILTERS_KEY, JSON.stringify(f)); paint(); });

  paint();
  q<HTMLElement>(`[data-iss-src="${f.source}"]`).focus(); // focus moves into the panel, on the selected source
  void load();
}
