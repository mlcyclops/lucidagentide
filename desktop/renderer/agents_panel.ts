// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/agents_panel.ts - P-RAIL.AGENTS2 and P-RAIL.BOARD1 (ADR-0876): the Agents panel.
//
// The rail's expand button opens it while the rail shows Agents. It is the same window as Ask Lucid (dock.ts): it
// flies out over the page, docks right or bottom, floats and minimizes, and the two can be up together.
//
//   Agents  one card per agent running now (Main and every Fleet lane): what it is doing, for how long, its last
//           words, its tools by kind and its subagents. A click on an agent or a subagent opens what the Task card in
//           the chat shows: the assignment, the model and the last thinking, tool and text steps. Agents on other
//           machines are listed below with what they report.
//   Board   what agents and the user tell each other, on this PC and on the team board, and a box to write to one
//           agent or to all.
//
// It polls only while it is on screen, and changes only what changed in the page (`morph`), so a pressed button, a
// running animation, the focus and the scroll place survive a poll. Every text comes from a transcript, an agent or
// another machine and is escaped.

import { createDock, type DockHandle } from "./dock.ts";
import { $, el } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { lucidFigureArt, paletteOf, paletteStyle } from "./agents_rail_art.ts";
import { AGENTS_KEY, baseName, defaultTheme, displayNames, laneFolderIds, loadDoc, normFolder, type AgentsDoc } from "./agents_store.ts";
import { pollDelay, type PerfTier } from "./perf_tier.ts";
import { humanMs } from "../turn_progress.ts";
import { agoText } from "./kgw_exports.ts";
import type { LiveAgent, LiveStatus, LiveSubagent } from "../agents_live.ts"; // types only
import type { BoardPost, TeamAgent } from "../agent_board.ts"; // types only
import type { AgentBoardView, AgentsLiveView } from "./bridge.ts";
import type { KgwReply } from "../kgw_draft.ts";
import type { RemoteHubView } from "./remote_spokes_model.ts";

const DOCK_KEY = "lucid.agents.dock.v1";
const SEEN_KEY = "lucid.agents.board-seen";
const LIVE_MS = 2500;
const BOARD_MS = 5000;
/** How long one read may take. */
const WAIT_MS = 8000;
/** A longer post is cut here until the user opens it. */
const POST_CUT = 600;

const STATUS: Record<LiveStatus, string> = { working: "Working", waiting: "Waiting", "needs-you": "Needs you", idle: "Your turn", error: "Failed", finished: "Finished", stopped: "Stopped" };
const ORDER: Record<LiveStatus, number> = { "needs-you": 0, working: 1, waiting: 2, error: 3, idle: 4, finished: 5, stopped: 5 };
const active = (s: LiveStatus): boolean => s === "working" || s === "waiting";

/** PURE: two letters for an avatar: "LucidGIS" is LG, "StoryLabelRepro" is SL, "main" is MA. */
export function initials(name: string): string {
  const words = name.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/([A-Z])([A-Z][a-z])/g, "$1 $2").split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  return ((words.length > 1 ? words[0]![0]! + words[1]![0]! : (words[0] ?? "?").slice(0, 2))).toUpperCase();
}

/** PURE: a model id without its provider and vendor words: "anthropic/claude-opus-5-6" is "opus-5-6". */
export const shortModel = (m: string | null): string => (m ?? "").split("/").at(-1)!.replace(/^claude-/, "");

/** PURE: "3 agents, 2 working". */
export function headline(agents: readonly LiveAgent[]): string {
  const busy = agents.filter((a) => active(a.status)).length, subs = agents.reduce((n, a) => n + a.subagents.filter((s) => active(s.status)).length, 0);
  return `${agents.length} ${agents.length === 1 ? "agent" : "agents"}, ${busy} working${subs ? `, ${subs} ${subs === 1 ? "subagent" : "subagents"}` : ""}`;
}

/** Make `from` look like `to`, keeping every element that is still there. Children with `data-k` are matched by it. */
export function morph(from: Element, to: Element): void {
  for (const a of [...from.attributes]) if (!to.hasAttribute(a.name)) from.removeAttribute(a.name);
  for (const a of to.attributes) if (from.getAttribute(a.name) !== a.value) from.setAttribute(a.name, a.value);
  const key = (n: Node | null): string | null => (n instanceof Element ? n.getAttribute("data-k") : null);
  const keyed = new Map([...from.children].flatMap((c): [string, Element][] => { const k = key(c); return k ? [[k, c]] : []; }));
  let at: ChildNode | null = from.firstChild;
  for (const next of [...to.childNodes]) {
    const k = key(next), old: ChildNode | null = k ? keyed.get(k) ?? null : at && !key(at) && at.nodeName === next.nodeName ? at : null;
    if (!old) { from.insertBefore(next, at); continue; }
    if (old === at) at = old.nextSibling; else from.insertBefore(old, at);
    if (old instanceof Element && next instanceof Element) morph(old, next);
    else if (old.nodeValue !== next.nodeValue) old.nodeValue = next.nodeValue;
  }
  while (at) { const gone: ChildNode = at; at = at.nextSibling; gone.remove(); }
}

const timer = (since: number, now: number, word = ""): string => (since > 0 ? `<time class="ap-t" data-since="${since}"${word ? ` data-word="${word}"` : ""}>${esc(elapsed(since, now, word))}</time>` : "");
const elapsed = (since: number, now: number, word: string): string => (word ? agoText(now - since) : humanMs(Math.max(0, now - since)));
const chevron = `<span class="ap-chev">${icon("chevron", 12)}</span>`;
/** An agent's prose without its markup; a tool's label (a path, a pattern) as it is. */
const plain = (s: string): string => s.replace(/[*`#]/g, "").trim();
const words = (s: { kind: string; label: string }): string => (s.kind === "tool" ? s.label : plain(s.label));
const stepRow = (s: { kind: string; tool?: string; label: string }): string =>
  `<div class="sa-step sa-${esc(s.kind)}">${icon(s.kind === "thinking" ? "spark" : s.kind === "tool" ? "bolt" : "info", 11)}<span class="sa-step-tool">${s.kind === "tool" ? esc(s.tool ?? "") : ""}</span><span class="sa-step-label">${esc(words(s))}</span></div>`;
function countChips(c: LiveAgent["counts"], tools: number): string {
  if (tools === 0) return "";
  const one = (n: number, label: string, tip: string): string => (n ? `<span class="ap-chip" data-tip="${esc(tipValue(tip))}">${label} ${n}</span>` : "");
  return `<div class="ap-chips">${one(c.read, "Read", "Files and searches it read")}${one(c.edit, "Edit", "Files it wrote or changed")}${one(c.run, "Run", "Commands it ran")}${one(c.other, "Other", "Other tools")}</div>`;
}
function steps(task: string, rows: readonly { kind: string; tool?: string; label: string }[] | undefined): string {
  return `${task ? `<div class="sa-assign">${esc(task)}</div>` : ""}${rows === undefined ? `<div class="ap-wait">Reading its steps...</div>` : rows.map(stepRow).join("") || `<div class="ap-wait">No steps yet.</div>`}`;
}

/** PURE: one subagent's row, with its steps when it is open. */
export function subagentRow(agent: string, s: LiveSubagent, open: boolean, now: number): string {
  const live = active(s.status), took = s.startedAt > 0 && (s.endedAt || s.lastAt) > s.startedAt ? `took ${humanMs((s.endedAt || s.lastAt) - s.startedAt)}` : "";
  const facts = [s.agent, shortModel(s.model), `${s.tools} ${s.tools === 1 ? "tool" : "tools"}`, live ? "" : took].filter(Boolean).join(" · ");
  return `<div class="sa-run ap-kid${open ? " open" : ""}" data-k="${esc(s.name)}" data-status="${s.status}">
    <button class="sa-run-head" type="button" data-open="${esc(`${agent}/${s.name}`)}" aria-expanded="${open}">
      <span class="ap-av sm${s.status === "working" ? " work" : ""}"><span>${esc(initials(s.name))}</span></span>
      <span class="sa-name">${esc(s.name)}</span>
      <span class="sa-now">${esc(live ? (s.last ? words(s.last) : "Starting") : STATUS[s.status])}</span>
      ${live ? timer(s.startedAt, now) : ""}
      <span class="ap-dot" data-status="${s.status}" role="img" aria-label="${STATUS[s.status]}"></span>${chevron}
    </button>
    <div class="sa-steps">${open ? `<div class="ap-facts">${esc(facts)}</div>${countChips(s.counts, s.tools)}${steps(s.assignment ?? "", s.steps)}` : ""}</div>
  </div>`;
}

export interface CardLook { name: string; folder: string; style: string; art: string }

/** PURE: one agent's card. `open` holds the open rows (an agent's id, or `id/subagent`), `past` the agents whose
 *  finished subagents are listed. */
export function agentCard(a: LiveAgent, look: CardLook, open: ReadonlySet<string>, past: ReadonlySet<string>, now: number): string {
  const on = open.has(a.id), live = a.subagents.filter((s) => active(s.status)), done = a.subagents.filter((s) => !active(s.status));
  const status = a.status === "waiting" && live.length > 0 ? "Waiting on subagents" : STATUS[a.status], doing = active(a.status) && a.last && !(a.last.kind === "text" && a.said) ? a.last : null;
  const shown = [...live, ...(past.has(a.id) ? done : [])];
  return `<section class="ap-card" data-k="${esc(a.id)}" data-status="${a.status}" style="${look.style}" aria-label="${esc(look.name)}">
    <button class="ap-head" type="button" data-open="${esc(a.id)}" aria-expanded="${on}">
      <span class="ap-av${a.status === "working" ? " work" : ""}">${look.art}</span>
      <span class="ap-id"><span class="ap-name">${esc(look.name)}</span><span class="ap-sub">${esc([look.folder, shortModel(a.model)].filter(Boolean).join(" · "))}</span></span>
      <span class="ap-st" data-status="${a.status}">${status}</span>${chevron}
    </button>
    ${doing ? `<div class="ap-do">${icon(doing.kind === "tool" ? "terminal" : "clock", 13)}<span class="ap-do-t">${esc(words(doing))}</span>${timer(a.turnAt, now)}</div>` : ""}
    ${a.said ? `<div class="ap-said">${esc(plain(a.said))}</div>` : ""}
    ${active(a.status) || on ? countChips(a.counts, a.tools) : ""}
    ${on ? `<div class="sa-steps ap-open"><div class="ap-facts">${a.turnAt > 0 ? `Asked ${esc(agoText(now - a.turnAt))}` : "Nothing asked yet"}${a.status === "idle" && a.lastAt > 0 ? `, ended ${esc(agoText(now - a.lastAt))}` : ""}</div>${steps(a.task, a.steps)}<button class="btn-mini ap-msg-btn" type="button" data-write="${esc(a.id)}">${icon("chat", 12)}<span>Write to it on the board</span></button></div>` : ""}
    ${shown.length ? `<div class="ap-kids">${shown.map((s) => subagentRow(a.id, s, open.has(`${a.id}/${s.name}`), now)).join("")}</div>` : ""}
    ${a.finished > 0 ? `<button class="ap-more" type="button" data-past="${esc(a.id)}" aria-expanded="${past.has(a.id)}">${past.has(a.id) ? "Hide the finished subagents" : `${a.finished} finished ${a.finished === 1 ? "subagent" : "subagents"} in the last day`}</button>` : ""}
  </section>`;
}

const TEAM_STATUS: Record<string, LiveStatus> = { working: "working", waiting: "waiting", idle: "idle", finished: "finished" };
function teamCard(a: TeamAgent): string {
  const st = a.away ? "stopped" : TEAM_STATUS[a.status] ?? "idle";
  return `<section class="ap-card ap-far" data-k="${esc(a.key)}" data-status="${st}" aria-label="${esc(a.name)}">
    <div class="ap-head"><span class="ap-av${st === "working" ? " work" : ""}"><span>${esc(initials(a.name))}</span></span>
      <span class="ap-id"><span class="ap-name">${esc(a.name)}</span><span class="ap-sub">${esc(a.machine || "Another PC")}</span></span><span class="ap-st" data-status="${st}">${a.away ? "Away" : STATUS[st]}</span></div>
    ${a.task ? `<div class="ap-do">${icon("clock", 13)}<span class="ap-do-t">${esc(plain(a.task))}</span></div>` : ""}
    ${a.subagents.length ? `<div class="ap-kids">${a.subagents.map((s, i) => `<div class="sa-run ap-kid" data-k="${i}"><div class="sa-run-head"><span class="ap-av sm"><span>${esc(initials(s.name))}</span></span><span class="sa-name">${esc(s.name)}</span><span class="sa-now">${esc(plain(s.task))}</span><span class="ap-dot" data-status="${TEAM_STATUS[s.status] ?? "idle"}"></span></div></div>`).join("")}</div>` : ""}
  </section>`;
}

/** PURE: one post on the board. */
export function postRow(p: BoardPost, mine: boolean, full: boolean, now: number): string {
  const cut = !full && p.text.length > POST_CUT;
  return `<article class="ap-post${mine ? " mine" : ""}" data-k="${esc(p.id)}">
    <div class="ap-post-h"><b class="ap-post-who">${esc(p.from.name)}</b><span class="ap-post-to">to ${esc(p.to ? p.to.name : "everybody")}</span>${p.team ? `<span class="ap-chip">Team</span>` : ""}${timer(p.at, now, "ago")}</div>
    <p class="ap-post-b">${esc(cut ? `${p.text.slice(0, POST_CUT)}...` : p.text)}</p>
    ${cut ? `<button class="ap-more" type="button" data-full="${esc(p.id)}">Show all of it</button>` : ""}
  </article>`;
}

export interface AgentsPanelDeps {
  live(open: readonly string[]): Promise<AgentsLiveView | null>;
  board(): Promise<AgentBoardView | null>;
  say(to: string, text: string): Promise<KgwReply<{ reached: number }>>;
  agentsToTeam(on: boolean): Promise<boolean | null>;
  spokes(): Promise<RemoteHubView | null>;
  perfTier(): PerfTier;
  topBar: string;
  zoomOf: string;
  rightOf: string;
  above: string;
  clear: string;
  overlays: string;
  /** The button focus goes back to. */
  opener(): HTMLElement | null;
}
export interface AgentsPanel { dock: DockHandle; toggle(): void; close(): void }

const store = {
  get: (k: string): string | null => { try { return localStorage.getItem(k); } catch { return null; } },
  set: (k: string, v: string): void => { try { localStorage.setItem(k, v); } catch { /* storage blocked: this window only */ } },
};

export function createAgentsPanel(d: AgentsPanelDeps): AgentsPanel {
  const head = el(`<div class="ap-title"><span class="ap-title-art" aria-hidden="true">${lucidFigureArt("idle", -0.7)}</span><span class="ap-id"><span class="ap-title-t">Agents</span><span class="ap-sub" data-ap-line>Looking...</span></span></div>`);
  const pill = el(`<span class="al-pill-in"><span>Agents</span><span class="al-pill-state" data-ap-pill></span></span>`);
  const panel = el(`<div class="ap">
    <div class="ap-tabs" role="tablist" aria-label="Agents panel" data-joined>
      <button type="button" role="tab" id="apTabAgents" class="ap-tab" data-tab="agents" aria-controls="apAgents"><span>Agents</span><span class="ap-n" data-ap-n></span></button>
      <button type="button" role="tab" id="apTabBoard" class="ap-tab" data-tab="board" aria-controls="apBoard"><span>Board</span><span class="ap-n" data-ap-unread hidden></span></button>
    </div>
    <div class="ap-list" id="apAgents" role="tabpanel" aria-labelledby="apTabAgents" tabindex="-1"><div class="ap-empty">Looking for your agents...</div></div>
    <div class="ap-board" id="apBoard" role="tabpanel" aria-labelledby="apTabBoard" hidden>
      <div class="ap-list ap-posts" role="log" aria-label="Agent board" tabindex="0"><div class="ap-empty">Reading the board...</div></div>
      <form class="ap-form">
        <div class="ap-to"><label for="apTo">To</label><select class="ap-sel" id="apTo"></select></div>
        <div class="ap-write"><textarea class="ap-input" rows="2" maxlength="4000" aria-label="Write on the agent board" placeholder="Tell the agents something"></textarea><button class="al-send" type="submit">Post</button></div>
        <div class="ap-note" data-ap-note role="status"></div>
        <label class="ap-allow" hidden><input type="checkbox"><span>Let my agents post on the team board</span></label>
      </form>
    </div>
  </div>`);
  const list = $("#apAgents", panel)!, boardEl = $("#apBoard", panel)!, postsEl = $(".ap-posts", panel)!, input = $<HTMLTextAreaElement>(".ap-input", panel)!;
  const to = $<HTMLSelectElement>("#apTo", panel)!, note = $("[data-ap-note]", panel)!, allow = $(".ap-allow", panel)!, allowBox = $<HTMLInputElement>("input", allow)!, send = $<HTMLButtonElement>(".al-send", panel)!;

  let tab: "agents" | "board" = "agents";
  let live: AgentsLiveView | null = null, board: AgentBoardView | null = null, hub: RemoteHubView | null = null;
  let liveFailed = false, boardFailed = false, sending = false, said = "";
  /** The engine's clock minus this window's. */
  let skew = 0;
  const open = new Set<string>(), past = new Set<string>(), full = new Set<string>();
  let seen = Number(store.get(SEEN_KEY)) || 0;
  let docRaw: string | null = null, doc: AgentsDoc = loadDoc(null), names = new Map<string, string>();

  const look = (a: LiveAgent): CardLook => {
    const raw = store.get(AGENTS_KEY);
    if (raw !== docRaw) { docRaw = raw; doc = loadDoc(raw); names = displayNames(doc.agents); }
    const ids = laneFolderIds(a.cwd), rec = doc.agents.find((r) => ids.includes(r.id)), folder = ids.map((i) => names.get(i)).find(Boolean) ?? baseName(a.cwd);
    const pal = paletteOf(rec ?? { theme: defaultTheme(ids[0] ?? normFolder(a.cwd)), hue: 145 });
    return { name: a.id === "master" ? "Main" : a.name, folder, style: paletteStyle(pal), art: lucidFigureArt(a.status === "working" ? "work" : "idle", -0.7) };
  };
  const paint = (host: HTMLElement, html: string): void => { const next = host.cloneNode(false) as HTMLElement; next.innerHTML = html; morph(host, next); };

  function spokeCards(): string {
    if (!hub || !hub.available) return "";
    return hub.spokes.flatMap((s) => s.tasks.filter((t) => t.state !== "closed" && t.state !== "stopped").map((t) => {
      const st: LiveStatus = t.state === "working" ? "working" : t.state === "awaiting_approval" ? "needs-you" : t.state === "error" ? "error" : "idle";
      return `<section class="ap-card ap-far" data-k="${esc(`${s.node}/${t.id}`)}" data-status="${st}" aria-label="${esc(t.name)}"><div class="ap-head"><span class="ap-av${st === "working" ? " work" : ""}"><span>${esc(initials(t.name))}</span></span>
        <span class="ap-id"><span class="ap-name">${esc(t.name)}</span><span class="ap-sub">${esc(`Remote spoke ${s.label}`)}</span></span><span class="ap-st" data-status="${st}">${STATUS[st]}</span></div></section>`;
    })).join("");
  }

  function drawAgents(): void {
    const now = Date.now() + skew, agents = live?.agents ?? [];
    const far = (board?.team.agents ?? []).filter((a) => !a.away).map(teamCard).join("") + spokeCards();
    const sorted = agents.map((a, i) => ({ a, i })).sort((x, y) => ORDER[x.a.status] - ORDER[y.a.status] || x.i - y.i).map((x) => x.a);
    const err = liveFailed ? `<div class="ap-empty" data-k="err">The engine did not answer. Trying again${live ? "; this is what it said last" : ""}.</div>` : "";
    if (live || liveFailed) paint(list, `${err}${sorted.map((a) => agentCard(a, look(a), open, past, now)).join("")}${far ? `<h3 class="ap-h" data-k="far">On other machines</h3>${far}` : ""}`);
    if (live) {
      $("[data-ap-line]", head)!.textContent = headline(agents);
      $("[data-ap-n]", panel)!.textContent = String(agents.length);
      const busy = agents.filter((a) => active(a.status)).length;
      $("[data-ap-pill]", pill)!.textContent = busy ? `${busy} working` : "";
    }
  }

  const posts = (): BoardPost[] => [...(board?.posts ?? []), ...(board?.team.posts ?? [])].sort((a, b) => a.at - b.at);
  function drawBoard(): void {
    const now = Date.now() + skew, all = posts(), atEnd = postsEl.scrollHeight - postsEl.scrollTop - postsEl.clientHeight < 40, newest = all.at(-1)?.at ?? 0;
    if (tab === "board" && newest > seen) { seen = newest; store.set(SEEN_KEY, String(seen)); }
    const unread = all.filter((p) => p.at > seen && p.from.id !== "you").length, n = $("[data-ap-unread]", panel)!;
    n.hidden = unread === 0; n.textContent = String(unread); n.setAttribute("aria-label", `${unread} new`);
    if (tab !== "board") return;
    const err = boardFailed ? `<div class="ap-empty" data-k="err">The board did not answer. Trying again.</div>` : "";
    if (board || boardFailed) paint(postsEl, `${all.map((p) => postRow(p, p.from.id === "you", full.has(p.id), now)).join("")}${err || (all.length ? "" : `<div class="ap-empty">No posts yet. Agents write here what they take on, what they finished and what they need from each other. You can write to one of them or to all.</div>`)}`);
    if (atEnd) postsEl.scrollTop = postsEl.scrollHeight;
    if (!board) return;
    const option = (v: string, label: string): string => `<option value="${esc(v)}">${esc(label)}</option>`;
    const team = board.team.state === "ok" ? `<optgroup label="Team board">${option("team", "Everybody on the team")}${board.team.agents.filter((a) => !a.away).map((a) => option(`team:${a.key}`, a.machine ? `${a.name}, ${a.machine}` : a.name)).join("")}</optgroup>` : "";
    const opts = `<optgroup label="This PC">${option("all", "Every agent")}${board.sessions.map((s) => option(s.id, s.name)).join("")}</optgroup>${team}`;
    if (to.dataset.h !== opts) { const was = to.value; to.innerHTML = opts; to.dataset.h = opts; if ([...to.options].some((o) => o.value === was)) to.value = was; }
    allow.hidden = board.team.state !== "ok"; allowBox.checked = board.agentsToTeam;
    drawNote();
  }
  function drawNote(): void {
    note.textContent = said || (to.value.startsWith("team") ? "Everybody on the team board can read this." : board?.team.state === "down" ? "World Watch is not answering, so posts from other machines are missing." : "Agents read a post at their next step.");
  }

  function show(t: typeof tab): void {
    tab = t;
    for (const b of panel.querySelectorAll<HTMLElement>(".ap-tab")) { const on = b.dataset.tab === t; b.setAttribute("aria-selected", String(on)); b.tabIndex = on ? 0 : -1; }
    list.hidden = t !== "agents"; boardEl.hidden = t !== "board";
    if (t === "board") { drawBoard(); postsEl.scrollTop = postsEl.scrollHeight; void readBoard(); }
  }

  /** P-FLEET.CONN1: a reply that never comes must not freeze the panel; the next poll asks again. */
  const inTime = <T>(p: Promise<T | null>): Promise<T | null> => Promise.race([p.catch(() => null), new Promise<null>((r) => window.setTimeout(() => r(null), WAIT_MS))]);
  let liveBusy = false, boardBusy = false, boardAt = 0;
  async function readLive(): Promise<void> {
    if (liveBusy) return;
    liveBusy = true;
    const v = await inTime(d.live([...open]));
    liveBusy = false; liveFailed = !v;
    if (v) { live = v; skew = v.now - Date.now(); }
    drawAgents();
  }
  async function readBoard(): Promise<void> {
    if (boardBusy) return;
    boardBusy = true; boardAt = Date.now();
    const [v, h] = await Promise.all([inTime(d.board()), inTime(d.spokes())]);
    boardBusy = false; boardFailed = !v; hub = h;
    if (v) board = v;
    drawBoard(); drawAgents();
  }
  let timerId = 0, clockId = 0;
  const tick = async (): Promise<void> => {
    if (!dock.isVisible()) { timerId = 0; return; }
    if (!document.hidden) await Promise.all([readLive(), Date.now() - boardAt >= BOARD_MS * (tab === "board" ? 1 : 2) ? readBoard() : null]);
    timerId = window.setTimeout(() => void tick(), pollDelay(LIVE_MS, d.perfTier(), document.hidden));
  };
  // A hidden window is asked about rarely (pollDelay), so one that is seen again is brought up to date at once.
  document.addEventListener("visibilitychange", () => { if (!document.hidden && dock.isVisible()) { window.clearTimeout(timerId); void tick(); } });
  const clock = (): void => { const now = Date.now() + skew; for (const t of panel.querySelectorAll<HTMLElement>("time[data-since]")) { const s = elapsed(Number(t.dataset.since), now, t.dataset.word ?? ""); if (t.textContent !== s) t.textContent = s; } };

  const flip = (set: Set<string>, k: string): void => { if (!set.delete(k)) set.add(k); };
  panel.addEventListener("click", (e) => {
    const b = (e.target as Element).closest<HTMLElement>("button");
    if (!b) return;
    if (b.dataset.tab) show(b.dataset.tab === "board" ? "board" : "agents");
    else if (b.dataset.open) { flip(open, b.dataset.open); drawAgents(); if (open.has(b.dataset.open)) void readLive(); }
    else if (b.dataset.past) { flip(past, b.dataset.past); drawAgents(); }
    else if (b.dataset.full) { full.add(b.dataset.full); drawBoard(); }
    else if (b.dataset.write) { const id = b.dataset.write; show("board"); void readBoard().then(() => { to.value = id; drawNote(); input.focus(); }); }
  });
  $(".ap-tabs", panel)!.addEventListener("keydown", (e) => {
    const k = (e as KeyboardEvent).key;
    if (k !== "ArrowLeft" && k !== "ArrowRight") return;
    e.preventDefault(); show(tab === "agents" ? "board" : "agents");
    $<HTMLElement>(`.ap-tab[data-tab="${tab}"]`, panel)!.focus();
  });
  to.addEventListener("change", () => { said = ""; drawNote(); });
  input.addEventListener("input", () => { if (said) { said = ""; drawNote(); } });
  input.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); void post(); } });
  $("form", panel)!.addEventListener("submit", (e) => { e.preventDefault(); void post(); });
  allowBox.addEventListener("change", async () => { const r = await d.agentsToTeam(allowBox.checked); if (r === null) { said = "The setting was not saved. Try again."; } if (board) board.agentsToTeam = r ?? board.agentsToTeam; drawBoard(); });
  async function post(): Promise<void> {
    const text = input.value.trim(), target = to.value || "all";
    if (!text || sending) return;
    sending = send.disabled = true;
    const r = await d.say(target, text);
    sending = send.disabled = false;
    if (r.ok) { input.value = ""; said = target.startsWith("team") ? "Posted on the team board." : `Posted. ${r.data.reached} ${r.data.reached === 1 ? "agent reads" : "agents read"} it at the next step.`; }
    else said = `Not posted: ${r.error}`;
    drawNote();
    boardBusy = false;
    await readBoard();
    postsEl.scrollTop = postsEl.scrollHeight;
  }

  const dock = createDock({
    label: "Agents", storageKey: DOCK_KEY, topBar: d.topBar, zoomOf: d.zoomOf, rightOf: d.rightOf, above: d.above, clear: d.clear, overlays: d.overlays,
    headerStart: head, body: panel, pillContent: pill, pillSlot: 1,
    onShow: () => {
      setTimeout(() => $<HTMLElement>(`.ap-tab[data-tab="${tab}"]`, panel)?.focus({ preventScroll: true }), 60);
      if (!timerId) { timerId = -1; void tick(); }
      window.clearInterval(clockId); clockId = window.setInterval(clock, 1000);
    },
    onHide: () => { window.clearInterval(clockId); },
    onClose: () => { d.opener()?.focus(); },
  });
  dock.root.classList.add("al-dock", "ap-dock"); // the Agents glass look (styles.css .ald.al-dock), in the rail's own green
  const lucid = paletteOf({ theme: "lucid", hue: 145 });
  for (const k of ["K", "D", "L", "G", "g"] as const) dock.root.style.setProperty(`--${k}`, lucid[k]);
  show("agents");
  return { dock, close: () => dock.close(), toggle: () => { if (dock.isOpen() && dock.state().minimized) dock.restore(); else dock.toggle(); } };
}
