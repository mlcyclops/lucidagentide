// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/outside_agents.ts - P-XCLI.1 (ADR-0791): the Outside agents panel. Opened from the Fleet
// panel's More menu. It shows the switch (off by default; locked when managed policy decides), the three known
// agents with what was found on PATH, and one card per outside-agent lane, each labeled "Outside the Lucid gate".
// A card streams the agent's turn (polled from GET /api/xagents while the panel is open), shows its approval asks
// (Allow once or Deny, never Allow always) and offers Send, Cancel, Stop and Dismiss.
// P-TERM.2 (ADR-0801): an agent whose ACP adapter is missing offers Start in terminal (its CLI in a Terminal panel
// tab, in its own worktree); a chat card offers Continue in terminal (the CLI resumes the same conversation) or Open
// in terminal (a fresh CLI session, when it cannot); a card running in a terminal offers Show terminal and Stop.
//
// Everything the agent sends is rendered as escaped TEXT. Each card is built once per lane and only its regions
// are repainted when they change, so the message box keeps its text and focus across polls.

import { $, el } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { showToast } from "./ui.ts";
import { tipValue } from "./tip_text.ts";
import { authHeaders } from "./bridge.ts";
import { openTerminalPanel } from "./terminal_panel.ts";
import type { AgentDetection, PolicyView } from "../external_agents.ts";
import { OUTSIDE_LABEL, type XLaneStatus, type XLaneView, type XTurn } from "../external_lane_view.ts";

/** `terminal`: why no terminal can open now (managed policy, no helper), or "". */
interface Snapshot { policy: PolicyView; terminal: string; agents: AgentDetection[]; lanes: XLaneView[] }

const POLL_MS = 1000;

const STATUS_WORDS: Record<XLaneStatus, string> = { starting: "Starting", ready: "Ready", working: "Working", "needs-approval": "Needs you", error: "Error", stopped: "Stopped", terminal: "In terminal", ended: "Ended" };
const DETECT_WORDS: Record<AgentDetection["status"], string> = { ready: "Found", "no-adapter": "Adapter missing", missing: "Not installed" };

let dock: HTMLElement | null = null;
let timer: ReturnType<typeof setInterval> | null = null;
let polling = false;
let spawning = false;
const regionSigs = new Map<string, string>();
/** The last snapshot painted, so a click can repaint at once. */
let last: Snapshot | null = null;
/** Cards whose Stop is on its way: the button says so and cannot be pressed twice. */
const stoppingIds = new Set<string>();
/** What a refused card action said, shown on that card until its next action (the toast fades; this stays). */
const cardErrors = new Map<string, string>();

/** A poll gives up after 15 s; an action after 60 s (Start and Stop run git, and Stop waits up to 6 s for a terminal
 *  to end): never a button that waits forever. */
const POLL_TIMEOUT_MS = 15_000;
const ACTION_TIMEOUT_MS = 60_000;

async function call(path: string, body?: unknown): Promise<{ ok: boolean; data?: unknown; error?: string }> {
  try {
    const init: RequestInit = body === undefined
      ? { cache: "no-store", headers: authHeaders(), signal: AbortSignal.timeout(POLL_TIMEOUT_MS) }
      : { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body), signal: AbortSignal.timeout(ACTION_TIMEOUT_MS) };
    const r = (await (await fetch(path, init)).json()) as { ok?: boolean; data?: unknown; error?: string } | null;
    return r?.ok === true ? { ok: true, data: r.data } : { ok: false, error: typeof r?.error === "string" ? r.error : "The engine did not answer." };
  } catch {
    return { ok: false, error: "The engine did not answer." };
  }
}

function warnToast(title: string, desc?: string): void {
  showToast({ tone: "warn", title, desc: desc ?? "", timeout: 7000 });
}

export function openOutsideAgents(): void {
  if (dock) { dock.focus(); return; }
  dock = el(`<div id="xagentsDock" class="share-dock xa-dock side-panel" role="dialog" aria-label="Outside agents" tabindex="-1">
    <div class="share-dock-head">
      <span class="share-dock-grip">${icon("shield", 14)}</span>
      <span class="share-dock-title">Outside agents</span>
      <button class="share-dock-btn" type="button" data-xa-close aria-label="Close" data-tip="Close|Agents keep running. Stop each one from its card.">${icon("close", 13)}</button>
    </div>
    <div class="xa-body">
      <div class="set-note warn xa-warn">${icon("shield", 13)}<span>These agents run on your own subscription, outside the LUCID gate: LUCID does not scan what they read, write or run. Each one works only in its own copy of your project (a git worktree) and gets none of LUCID's keys or tools.</span></div>
      <div class="xa-policy" data-xa-policy></div>
      <div class="xa-agents" data-xa-agents></div>
      <div class="xa-lanes" data-xa-lanes></div>
    </div>
  </div>`);
  // Checklist 7: focus moves into the panel (so Esc reaches it) and goes back to the opener on close. The opener is
  // usually Fleet > More, whose button the Fleet header can repaint meanwhile: then the live one takes focus.
  const at = document.activeElement;
  opener = at instanceof HTMLElement && at !== document.body ? at : null;
  document.body.appendChild(dock);
  dock.addEventListener("click", (e) => void onClick(e));
  dock.addEventListener("change", (e) => void onChange(e));
  dock.addEventListener("keydown", onKey);
  dock.focus();
  regionSigs.clear();
  void refresh();
  timer = setInterval(() => void refresh(), POLL_MS);
}

let opener: HTMLElement | null = null;

export function closeOutsideAgents(): void {
  clearInterval(timer ?? undefined);
  timer = null;
  const hadFocus = !!dock?.contains(document.activeElement);
  dock?.remove();
  dock = null;
  regionSigs.clear();
  const back = opener?.isConnected ? opener : opener?.matches("[data-fleet-more]") ? document.querySelector<HTMLElement>("[data-fleet-more]") : null;
  opener = null;
  if (hadFocus) back?.focus();
}

async function refresh(): Promise<void> {
  if (!dock || polling) return;
  polling = true;
  try {
    const r = await call("/api/xagents");
    if (r.ok && dock) paint(r.data as Snapshot);
  } finally {
    polling = false;
  }
}

/** Replace a region's markup only when it changed (keeps scroll, focus and hover stable across polls). */
function region(host: Element | null, key: string, html: string): void {
  if (!host || regionSigs.get(key) === html) return;
  regionSigs.set(key, html);
  host.innerHTML = html;
}

function paint(s: Snapshot): void {
  if (!dock) return;
  last = s;
  // P-TERM.2: why the terminal choices are off (managed policy, no helper) is said, not only greyed out.
  const wants = s.agents.some((a) => a.status === "no-adapter") || s.lanes.some((l) => l.mode === "acp" && !l.closed);
  const term = s.terminal && wants ? `<div class="set-note xa-why">${icon("terminal", 13)}<span>${esc(s.terminal)} Start in terminal, Continue in terminal and Open in terminal need it.</span></div>` : "";
  region($("[data-xa-policy]", dock), "policy", policyHtml(s.policy) + term);
  region($("[data-xa-agents]", dock), "agents", s.agents.map((a) => agentHtml(a, s)).join(""));
  const host = $("[data-xa-lanes]", dock);
  if (!host) return;
  const live = new Set(s.lanes.map((l) => l.id));
  for (const card of [...host.querySelectorAll<HTMLElement>("[data-xa-lane]")]) {
    const id = card.dataset.xaLane ?? "";
    if (!live.has(id)) { card.remove(); cardErrors.delete(id); for (const k of [...regionSigs.keys()]) if (k.startsWith(`${id}:`)) regionSigs.delete(k); }
  }
  for (const lane of s.lanes) paintLane(host, lane, s);
}

function policyHtml(p: PolicyView): string {
  const who = p.org ? `Managed by ${p.org}` : "Managed by your organization";
  const toggle = `<label class="set-toggle xa-toggle"><input type="checkbox" data-xa-enable${p.enabled && !p.managed ? " checked" : ""}${p.managed ? " disabled" : ""}><span>Allow outside agents${p.managed ? ` (${esc(who)})` : ""}</span></label>`;
  return toggle + (p.allowed ? "" : `<div class="set-note xa-why">${icon("shield", 13)}<span>${esc(p.reason)}</span></div>`);
}

function agentHtml(a: AgentDetection, s: Snapshot): string {
  const p = s.policy;
  let start: string;
  if (a.status === "no-adapter") {
    // P-TERM.2: without its adapter, the same column offers its CLI in a terminal tab instead of a chat.
    const why = !p.allowed ? p.reason : s.terminal || `Runs ${a.label}'s own CLI in a tab of the Terminal panel, in its own copy of your workspace, outside the Lucid gate. Lucid sees nothing you type there.`;
    start = `<button class="btn-mini xa-start" type="button" data-xa-term="${esc(a.id)}"${p.allowed && !s.terminal ? "" : " disabled"} data-tip="${esc(tipValue(`Start ${a.label} in terminal`, why))}">${icon("terminal", 12)} Start in terminal</button>`;
  } else {
    const why = !p.allowed ? p.reason : a.status !== "ready" ? a.detail : `Start ${a.label} as an agent in its own copy of your workspace.`;
    start = `<button class="btn-mini xa-start" type="button" data-xa-start="${esc(a.id)}"${p.allowed && a.status === "ready" ? "" : " disabled"} data-tip="${esc(tipValue(`Start ${a.label}`, why))}">${icon("plus", 12)} Start</button>`;
  }
  return `<div class="xa-agent" data-xa-agent="${esc(a.id)}">
    <div class="xa-agent-row"><span class="xa-agent-name">${esc(a.label)}</span><span class="xa-chip xa-found-${esc(a.status)}">${esc(DETECT_WORDS[a.status])}</span>
      ${start}</div>
    <div class="xa-agent-detail">${esc(a.detail)}</div>
  </div>`;
}

function turnHtml(t: XTurn, lane: XLaneView): string {
  const steps = lane.caps.toolSteps && t.steps.length
    ? `<ul class="xa-steps">${t.steps.map((s) => `<li class="xa-step xa-step-${esc(s.status)}"><span class="xa-step-title">${esc(s.title)}</span></li>`).join("")}</ul>` : "";
  const plan = lane.caps.plan && t.plan.length
    ? `<ul class="xa-plan">${t.plan.map((e) => `<li class="xa-plan-${esc(e.status)}">${esc(e.content)}</li>`).join("")}</ul>` : "";
  const thinking = lane.caps.thinking && t.thinking ? `<details class="xa-thinking"><summary>Thinking</summary><div class="xa-pre">${esc(t.thinking)}</div></details>` : "";
  const reply = t.text ? `<div class="xa-reply xa-pre" data-xa-reply>${esc(t.text)}</div>` : "";
  const err = t.error ? `<div class="xa-turn-error">${esc(t.error)}</div>` : t.stopReason === "cancelled" ? `<div class="xa-turn-note">Canceled.</div>` : "";
  return `<div class="xa-turn"><div class="xa-you xa-pre">${esc(t.prompt)}</div>${thinking}${plan}${steps}${reply}${err}</div>`;
}

function paintLane(host: Element, lane: XLaneView, s: Snapshot): void {
  let card = host.querySelector<HTMLElement>(`[data-xa-lane="${lane.id}"]`);
  if (!card) {
    card = el(`<div class="xa-lane" data-xa-lane="${esc(lane.id)}">
      <div class="xa-lane-head" data-xa-head></div>
      <div class="xa-lane-meta" data-xa-meta></div>
      <div class="xa-log" data-xa-log></div>
      <div data-xa-ask></div>
      <div data-xa-err></div>
      <div class="xa-bar" data-xa-bar><textarea class="xa-input" data-xa-input rows="2" placeholder="Message ${esc(lane.label)}"></textarea><button class="btn-mini xa-send" type="button" data-xa-send>${icon("send", 12)} Send</button></div>
      <div class="xa-actions" data-xa-actions></div>
    </div>`);
    host.appendChild(card);
  }
  // Its own attribute name: `data-xa-term` is the Start in terminal button's, and sharing it made the card match it.
  if (card.dataset.xaTerminal !== lane.terminalId) card.dataset.xaTerminal = lane.terminalId;
  const inTerminal = lane.mode === "terminal";
  const k = (r: string): string => `${lane.id}:${r}`;
  region($("[data-xa-head]", card), k("head"), `<span class="xa-lane-name">${esc(lane.label)}</span><span class="xa-gate" data-xa-gate data-tip="${esc(tipValue(OUTSIDE_LABEL, "LUCID's gate does not scan this agent's tool calls or results. It runs in its own copy of your project with none of LUCID's keys or tools."))}">${icon("shield", 11)}<span>${OUTSIDE_LABEL}</span></span><span class="xa-chip xa-st-${esc(lane.status)}" data-xa-status>${esc(STATUS_WORDS[lane.status])}</span>`);
  region($("[data-xa-meta]", card), k("meta"), `<span class="xa-branch" data-tip="${esc(tipValue("Its copy of your project", lane.worktree))}">Branch ${esc(lane.branch)}</span>`);
  const log = $("[data-xa-log]", card);
  const atBottom = !log || log.scrollHeight - log.scrollTop - log.clientHeight < 24;
  const empty = inTerminal ? `It runs in the Terminal panel. Lucid sees none of what you type there or what ${esc(lane.label)} does.` : `Send ${esc(lane.label)} a message to start.`;
  region(log, k("log"), lane.turns.length ? lane.turns.map((t) => turnHtml(t, lane)).join("") : `<div class="xa-empty">${empty}</div>`);
  if (log && atBottom) log.scrollTop = log.scrollHeight;
  region($("[data-xa-ask]", card), k("ask"), lane.ask
    ? `<div class="xa-ask" data-xa-ask-id="${lane.ask.id}"><div class="xa-ask-title">${esc(lane.label)} wants to: ${esc(lane.ask.title)}</div><div class="xa-ask-btns">${lane.ask.options.map((o) => `<button class="btn-mini xa-opt${o.kind.startsWith("reject") ? " xa-opt-deny" : ""}" type="button" data-xa-opt="${esc(o.optionId)}">${esc(o.kind === "allow_once" ? "Allow once" : o.kind.startsWith("reject") ? "Deny" : o.name)}</button>`).join("")}</div></div>`
    : "");
  const refused = cardErrors.get(lane.id) ?? "";
  const errText = [refused, lane.error, lane.note].filter(Boolean).join(" ");
  region($("[data-xa-err]", card), k("err"), errText ? `<div class="set-note${lane.error || refused ? " warn" : ""} xa-lane-note">${icon("shield", 13)}<span>${esc(errText)}</span></div>` : "");
  const busy = lane.status === "working" || lane.status === "needs-approval";
  const actions = [
    busy && lane.caps.cancel ? `<button class="btn-mini" type="button" data-xa-cancel>Cancel</button>` : "",
    handoffHtml(lane, s),
    lane.status === "terminal" ? `<button class="btn-mini" type="button" data-xa-show data-tip="${esc(tipValue("Show terminal", `Brings up the Terminal panel tab ${lane.label} runs in.`))}">${icon("terminal", 12)} Show terminal</button>` : "",
    lane.closed ? `<button class="btn-mini" type="button" data-xa-remove>Dismiss</button>`
      : stoppingIds.has(lane.id) ? `<button class="btn-mini" type="button" data-xa-stop disabled>Stopping</button>`
      : `<button class="btn-mini" type="button" data-xa-stop data-tip="${esc(tipValue("Stop", `Ends the agent${inTerminal ? " and its terminal" : ""} and closes its copy of your project. Its work is committed on its branch first.`))}">Stop</button>`,
  ].join("");
  region($("[data-xa-actions]", card), k("actions"), actions);
  // A poll writes nothing that did not change (ADR-0801): no attribute or property is touched on an unchanged card,
  // so nothing under the pointer moves or re-renders between a press and its release.
  const bar = $<HTMLElement>("[data-xa-bar]", card);
  if (bar && bar.hidden !== inTerminal) bar.hidden = inTerminal;
  const input = $<HTMLTextAreaElement>("[data-xa-input]", card);
  const send = $<HTMLButtonElement>("[data-xa-send]", card);
  const inputOff = lane.closed || lane.status === "stopped";
  if (input && input.disabled !== inputOff) input.disabled = inputOff;
  if (send && send.disabled !== (lane.status !== "ready")) send.disabled = lane.status !== "ready";
}

/** P-TERM.2 (ADR-0801): a chat card's way into the terminal. Continue in terminal when the agent's CLI resumes this
 *  conversation by its id and there is one; Open in terminal (a fresh session, said so) otherwise. Shown only while
 *  its CLI is on PATH; off (with why) while a turn runs or the terminal or outside agents are off. */
function handoffHtml(lane: XLaneView, s: Snapshot): string {
  const agent = s.agents.find((a) => a.id === lane.agentId);
  if (lane.mode !== "acp" || lane.closed || !agent?.cli || lane.status === "stopped") return "";
  const resume = agent.resume && lane.turns.length > 0;
  const label = resume ? "Continue in terminal" : "Open in terminal";
  const what = resume
    ? `Stops this chat and continues the same conversation in ${lane.label}'s own CLI, in a Terminal panel tab in this same copy of your project. Lucid sees nothing typed there.`
    : `Stops this chat and starts a new ${lane.label} session in a Terminal panel tab in this same copy of your project. ${agent.resume ? "There is no conversation to carry over yet." : `${lane.label}'s CLI cannot pick up this conversation, so it starts afresh.`} Lucid sees nothing typed there.`;
  const why = !s.policy.allowed ? s.policy.reason : s.terminal
    || (lane.status === "ready" || lane.status === "error" ? "" : lane.status === "starting" ? "The agent is still starting." : "Wait for its turn to end, or Cancel it.");
  return `<button class="btn-mini" type="button" data-xa-handoff${why ? " disabled" : ""} data-tip="${esc(tipValue(label, why || what))}">${icon("terminal", 12)} ${label}</button>`;
}

async function onClick(e: Event): Promise<void> {
  const t = e.target instanceof Element ? e.target : null;
  if (!t || !dock) return;
  if (t.closest("[data-xa-close]")) { closeOutsideAgents(); return; }
  // Buttons only: a terminal-backed agent's CARD once carried data-xa-term too (now data-xa-terminal), and a bare
  // attribute match turned every click inside that card (Stop included) into a second "Start in terminal".
  const start = t.closest<HTMLButtonElement>("button[data-xa-start], button[data-xa-term]");
  if (start) {
    if (spawning) return; // one spawn at a time: a double click must not make two worktrees
    spawning = true;
    try {
      const inTerminal = start.dataset.xaTerm !== undefined;
      const r = await call(inTerminal ? "/api/xagents/terminal" : "/api/xagents/spawn", { agentId: inTerminal ? start.dataset.xaTerm : start.dataset.xaStart });
      if (!r.ok) warnToast("Agent not started", r.error);
      else if (inTerminal) showTerminalOf(r.data);
    } finally { spawning = false; }
    await refresh();
    return;
  }
  const card = t.closest<HTMLElement>("[data-xa-lane]");
  const laneId = card?.dataset.xaLane;
  if (!card || !laneId) return;
  if (t.closest("[data-xa-send]")) { await sendFrom(card, laneId); return; }
  if (t.closest("[data-xa-show]")) { openTerminalPanel({ show: card.dataset.xaTerminal ?? "", opener: dock }); return; }
  const handoff = t.closest<HTMLButtonElement>("[data-xa-handoff]");
  if (handoff) {
    if (handoff.disabled) return;
    handoff.disabled = true; // the chat stops on the first click; a second must not race it
    const r = await call("/api/xagents/handoff", { laneId });
    if (!r.ok) warnToast("Not moved to the terminal", r.error);
    else showTerminalOf(r.data);
    await refresh();
    return;
  }
  const opt = t.closest<HTMLElement>("[data-xa-opt]");
  if (opt) {
    const askId = Number(opt.closest<HTMLElement>("[data-xa-ask-id]")?.dataset.xaAskId);
    const r = await call("/api/xagents/answer", { laneId, askId, optionId: opt.dataset.xaOpt });
    if (!r.ok) warnToast("Answer not sent", r.error);
    await refresh();
    return;
  }
  const act = t.closest("[data-xa-cancel]") ? "cancel" : t.closest("[data-xa-stop]") ? "stop" : t.closest("[data-xa-remove]") ? "remove" : "";
  if (!act || (act === "stop" && stoppingIds.has(laneId))) return;
  cardErrors.delete(laneId);
  if (act === "stop") { stoppingIds.add(laneId); if (last) paint(last); }
  const r = await call(`/api/xagents/${act}`, { laneId });
  stoppingIds.delete(laneId);
  if (!r.ok) {
    const title = act === "stop" ? "Agent not stopped" : act === "cancel" ? "Nothing to cancel" : "Not dismissed";
    cardErrors.set(laneId, `${title}: ${r.error ?? "The engine did not answer."}`);
    warnToast(title, r.error);
  }
  if (last) paint(last);
  await refresh();
}

/** Bring up the Terminal panel on the tab an agent's CLI now runs in (`{ lane: { terminalId } }`, the engine's reply),
 *  in front of this panel; hiding it hands focus back here. */
function showTerminalOf(data: unknown): void {
  const lane = data && typeof data === "object" && "lane" in data ? data.lane : null;
  const id = lane && typeof lane === "object" && "terminalId" in lane && typeof lane.terminalId === "string" ? lane.terminalId : "";
  if (id) openTerminalPanel({ show: id, opener: dock });
}

async function sendFrom(card: HTMLElement, laneId: string): Promise<void> {
  const input = $<HTMLTextAreaElement>("[data-xa-input]", card);
  const text = input?.value.trim() ?? "";
  if (!input || !text) return;
  const r = await call("/api/xagents/prompt", { laneId, text });
  if (!r.ok) { warnToast("Message not sent", r.error); return; }
  input.value = "";
  await refresh();
}

async function onChange(e: Event): Promise<void> {
  const box = e.target instanceof HTMLInputElement && e.target.matches("[data-xa-enable]") ? e.target : null;
  if (!box) return;
  const r = await call("/api/xagents/enabled", { enabled: box.checked });
  if (!r.ok) warnToast("Setting not changed", r.error);
  regionSigs.delete("policy"); // the box's checked state is the engine's, even when the change was refused
  await refresh();
}

function onKey(e: KeyboardEvent): void {
  if (e.key === "Escape") { e.stopPropagation(); closeOutsideAgents(); return; }
  const t = e.target instanceof HTMLTextAreaElement && e.target.matches("[data-xa-input]") ? e.target : null;
  if (t && e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    const card = t.closest<HTMLElement>("[data-xa-lane]");
    if (card?.dataset.xaLane) void sendFrom(card, card.dataset.xaLane);
  }
}
