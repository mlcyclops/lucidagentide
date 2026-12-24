// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_asks.ts - P-WORLDS.KG14 (ADR-0719): agent asks inside the Knowledge World.
//
// A tool-call approval (or any ask an agent blocks on) floats in the world's upper-left corner, naming the agent that
// needs it, with enough to decide, and is answered there without leaving the world. Nothing new in the engine: the
// asks come from the same two sources Visualize reads (Main's `permission` ChatEvent and the lanes' `permission`
// LaneEvent on `vizBus`, plus the fleet poll's `pendingApproval`) and are merged by viz_model.ts used headless
// (createVizState, applyEvent, applyFleet), so the ask rules (one open ask per lane, a subagent's folded onto its owner,
// the poll grace) are never re-implemented here. Answers go back through the existing paths: `respondMain` (Main's chat
// card) and `fleetAnswer` (a lane's grid card).
//
// Two layers in one file. `createAsksCore` is DOM-free (state, poll, timers, answer rules, the probe) and is what the
// tests drive; `createKgwAsks` adds the stack: it mounts once and patches its cards in place (a card is never rebuilt, so
// a focused button keeps focus), and it never takes focus on arrival (the user may be walking or playing the harmonica).
// Every agent-supplied string is escaped with `esc` or set with textContent.

import type { LaneAnswerView, LaneView } from "./bridge.ts";
import { ASK_CHANGED } from "../collab/fleet_status.ts";
import { askPress } from "../collab/ask_press.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import {
  applyEvent, applyFleet, askChoice, createVizState, drainNewApprovals, HUB_ID, pendingApprovals, resolveApproval,
  type AskType, type VizApproval, type VizNode, type VizState,
} from "./viz_model.ts";
import { vizBus, type VizBusEvent } from "./viz_bus.ts";

export interface KgwMainPermission {
  type: "permission"; id: string; tool: string; detail: string;
  options: { optionId: string; name: string; kind?: string }[];
  url?: string; egress?: boolean; localFile?: boolean; exec?: boolean; program?: string; reason?: string; danger?: boolean;
}

/** The fleet poll's reply as the asks read it (a FleetStatusView carries more). */
export interface KgwFleetReply { lanes: LaneView[]; masterModel?: string }

export interface KgwAsksDeps {
  /** The world's stage (position: relative); the stack mounts in it. */
  stage: HTMLElement;
  fleetStatus(): Promise<KgwFleetReply | null>;
  fleetAnswer(laneId: string, askId: string, allow: boolean, scope?: "once" | "session"): Promise<LaneAnswerView | null>;
  respondMain(id: string, optionId: string | null): void;
  explainCommand(command: string): Promise<{ ok: boolean; text?: string; error?: string } | null>;
  mainPending(): readonly KgwMainPermission[];
  /** A new ask arrived while the world is open (the view pings and shows a one-line notice). */
  onArrive?(count: number, newest: KgwAskView): void;
  now?(): number;
}

export interface KgwAskView {
  id: string; agent: string; model: string; lane: boolean;
  type: "tool" | "exec" | "egress" | "file"; tool: string; summary: string; danger: boolean;
  reason: string | null; url: string | null; program: string | null;
  /** Main: askChoice(options, "always") exists. A lane: always true ("Allow for this session"). */
  canAlways: boolean;
  expiresAt: number;
}

export interface KgwAsksProbe {
  started: boolean; collapsed: boolean; count: number;
  /** Ids of the cards on screen, top to bottom. */
  shown: string[];
  /** `expiresIn` is milliseconds left before the engine auto-denies the ask. */
  asks: (KgwAskView & { expiresIn: number; busy: boolean; error: string | null; explained: string | null })[];
}

export interface KgwAsks {
  /** Subscribe vizBus, replay mainPending, poll fleetStatus now and every POLL_MS. */
  start(): void;
  /** Unsubscribe, stop polling, remove the stack (state dropped). */
  stop(): void;
  probe(): KgwAsksProbe;
  /** Answer from outside (the demo or a keyboard path). False when the ask is not open or the answer did not go. */
  answer(id: string, choice: "once" | "always" | "deny"): Promise<boolean>;
}

export const POLL_MS = 3000;
const TICK_MS = 1000;
/** Cards on screen before "+N more". */
export const SHOW_MAX = 3;
export const MAIN_NAME = "Main agent";
export const NOT_HERE_LANE = "Not answered here. Answer it in the Fleet panel.";
export const NOT_HERE_MAIN = "Not answered here. Answer it in the chat.";
export const NOT_OFFERED = "This ask does not offer that choice. Answer it in the chat.";
export const NO_EXPLANATION = "No explanation available";

export type AskChoice = "once" | "always" | "deny";

// ------------------------------------------------------------------------------------------ pure helpers

const TYPE_LABEL: Record<AskType, string> = { tool: "Tool", exec: "Command", egress: "Website", file: "File" };

/** "4:59" for the milliseconds left (rounded up, never negative). */
export function fmtLeft(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** The host of a URL, or null when the text is not one. */
export function hostOf(text: string): string | null {
  try { return new URL(text).host || null; } catch { return null; }
}

/** The one-line danger note under a danger card (null when it is not flagged). */
export function dangerNote(v: Pick<KgwAskView, "danger" | "type">): string | null {
  if (!v.danger) return null;
  return v.type === "exec" ? "Review closely: runs on your machine" : v.type === "egress" ? "Opens a site" : v.type === "file" ? "Changes files" : "Review closely";
}

/** The ids on screen, top to bottom: none while collapsed, else the first SHOW_MAX (all once expanded with "+N more"). */
export function shownIds(ids: readonly string[], collapsed: boolean, showAll: boolean): string[] {
  if (collapsed) return [];
  return showAll ? [...ids] : ids.slice(0, SHOW_MAX);
}

/** A long preview gets the "Show all" toggle (the box clamps to 4 lines). */
export function isLongPreview(text: string): boolean {
  return text.length > 200 || text.split("\n").length > 4;
}

const optStr = (v: unknown): string | undefined => (typeof v === "string" && v.trim() ? v : undefined);

/** A Main `permission` ChatEvent, normalized (null when it is not one or has no id). */
export function asMain(e: unknown): KgwMainPermission | null {
  if (!e || typeof e !== "object") return null;
  const r = e as Record<string, unknown>;
  if (r.type !== "permission" || typeof r.id !== "string" || !r.id) return null;
  const options: KgwMainPermission["options"] = [];
  if (Array.isArray(r.options)) {
    for (const o of r.options as unknown[]) {
      if (!o || typeof o !== "object") continue;
      const q = o as Record<string, unknown>;
      if (typeof q.optionId !== "string" || !q.optionId) continue;
      options.push({ optionId: q.optionId, name: typeof q.name === "string" && q.name ? q.name : q.optionId, ...(typeof q.kind === "string" ? { kind: q.kind } : {}) });
    }
  }
  const m: KgwMainPermission = { type: "permission", id: r.id, tool: typeof r.tool === "string" ? r.tool : "", detail: typeof r.detail === "string" ? r.detail : "", options };
  const url = optStr(r.url), program = optStr(r.program), reason = optStr(r.reason);
  if (url) m.url = url;
  if (program) m.program = program;
  if (reason) m.reason = reason;
  if (r.egress === true) m.egress = true;
  if (r.localFile === true) m.localFile = true;
  if (r.exec === true) m.exec = true;
  if (r.danger === true) m.danger = true;
  return m;
}

/** One open ask as the stack shows it: the agent's name (Main's node is "Main agent"), its model, the ask, and what a
 *  Main ask's raw event adds (reason, url, program). */
export function askView(a: VizApproval, node: VizNode | undefined, main?: KgwMainPermission): KgwAskView {
  const lane = a.node !== HUB_ID;
  return {
    id: a.id,
    agent: lane ? node?.name || a.node : MAIN_NAME,
    model: node?.model ?? "",
    lane,
    type: a.type,
    tool: a.tool,
    summary: a.summary,
    danger: a.danger,
    reason: main?.reason ?? null,
    url: main?.url ?? null,
    program: main?.program ?? null,
    canAlways: lane ? true : askChoice(a.options ?? [], "always") !== null,
    expiresAt: a.expiresAt,
  };
}

export type AnswerPlan =
  | { via: "main"; optionId: string | null }
  | { via: "lane"; laneId: string; askId: string; allow: boolean; scope: "once" | "session" }
  | { via: "none"; reason: string };

/** How a choice is answered. Main: `once` and `always` need the option the ask offers (never a guess: sending null is a
 *  deny), `deny` is the reject option, else null (no option is a deny at the engine, fail-closed). A lane: allow or
 *  deny, `always` being "for this session". */
export function planAnswer(a: VizApproval, choice: AskChoice): AnswerPlan {
  if (a.node !== HUB_ID) return { via: "lane", laneId: a.node, askId: a.askId, allow: choice !== "deny", scope: choice === "always" ? "session" : "once" };
  const opt = askChoice(a.options ?? [], choice);
  if (choice === "deny") return { via: "main", optionId: opt?.optionId ?? null };
  return opt ? { via: "main", optionId: opt.optionId } : { via: "none", reason: NOT_OFFERED };
}

// ------------------------------------------------------------------------------------------------- core

type ExplainState = "idle" | "busy" | "done" | "failed";
interface Local { busy: boolean; error: string | null; explain: ExplainState; explained: string | null }

/** Events that can open, close or change an ask (everything else only feeds the model and needs no repaint). */
const ASK_EVENTS: ReadonlySet<string> = new Set(["permission", "permission-resolved", "status", "auto-approved", "done", "error", "no-response", "subagent"]);

export interface KgwAsksCore extends KgwAsks {
  /** One timer step: drop the asks past their time, fire onArrive for new ones, repaint. */
  tick(): void;
  /** One fleet poll (a no-op while one is in flight or when stopped). */
  poll(): Promise<void>;
  /** Ask for the AI explanation of a command ask (one request per ask). */
  explain(id: string): Promise<void>;
  explainState(id: string): ExplainState;
  toggleCollapse(): void;
  toggleMore(): void;
}

export function createAsksCore(d: Omit<KgwAsksDeps, "stage">, onChange: () => void): KgwAsksCore {
  const now = (): number => (d.now ? d.now() : Date.now());
  let s: VizState = createVizState(now());
  let running = false;
  let gen = 0;
  let off: (() => void) | null = null;
  let tickTimer: ReturnType<typeof setInterval> | null = null;
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let polling = false;
  let polled = false;
  let collapsed = false;
  let showAll = false;
  const mains = new Map<string, KgwMainPermission>();
  const local = new Map<string, Local>();

  const stateOf = (id: string): Local => {
    let l = local.get(id);
    if (!l) { l = { busy: false, error: null, explain: "idle", explained: null }; local.set(id, l); }
    return l;
  };
  const find = (id: string): VizApproval | undefined => pendingApprovals(s).find((a) => a.id === id);
  const viewOf = (a: VizApproval): KgwAskView => askView(a, s.nodes.get(a.node), mains.get(a.id));

  /** Drop expired asks (the engine already denied them) and the leftovers of closed ones, then repaint and ping for
   *  the new ones. `quiet` skips the ping for lane asks (the first poll finds what was open before the world did). */
  function settle(quiet = false): void {
    const t = now();
    for (const a of pendingApprovals(s)) if (a.expiresAt <= t) resolveApproval(s, a.id);
    const open = new Set(pendingApprovals(s).map((a) => a.id));
    for (const id of [...mains.keys()]) if (!open.has(id)) mains.delete(id);
    for (const id of [...local.keys()]) if (!open.has(id)) local.delete(id);
    if (open.size <= SHOW_MAX) showAll = false;
    const fresh = drainNewApprovals(s).filter((a) => !quiet || a.node === HUB_ID);
    onChange();
    const newest = fresh[fresh.length - 1];
    if (newest && d.onArrive) {
      try { d.onArrive(fresh.length, viewOf(newest)); } catch { /* a notice fault must not stop the stack */ }
    }
  }

  function onBus(ev: VizBusEvent): void {
    if (!running) return;
    if (ev.source === HUB_ID && ev.e.type === "permission") {
      const m = asMain(ev.e);
      if (m) mains.set(m.id, m);
    }
    applyEvent(s, ev, now());
    if (ASK_EVENTS.has(ev.e.type)) settle();
  }

  async function poll(): Promise<void> {
    if (!running || polling) return;
    polling = true;
    const g = gen;
    let r: KgwFleetReply | null = null;
    try { r = await d.fleetStatus(); } catch { r = null; }
    if (g !== gen) return; // stopped (and maybe started again) while the answer was on its way
    polling = false;
    if (!r || !Array.isArray(r.lanes)) return;
    applyFleet(s, r.lanes.map((l) => ({
      id: l.id, name: l.name, model: l.model, status: l.status,
      ...(l.pendingApproval ? { pendingApproval: l.pendingApproval } : {}),
    })), now(), r.masterModel);
    const first = !polled;
    polled = true;
    settle(first);
  }

  function tick(): void { if (running) settle(); }

  function start(): void {
    if (running) return;
    running = true;
    gen++;
    s = createVizState(now());
    polled = false;
    polling = false;
    off = vizBus.on(onBus);
    for (const raw of d.mainPending()) {
      const m = asMain(raw);
      if (!m) continue;
      mains.set(m.id, m);
      applyEvent(s, { source: HUB_ID, origin: "chat", e: m }, now());
    }
    drainNewApprovals(s); // asks raised before the world opened are on screen, not news
    onChange();
    tickTimer = setInterval(tick, TICK_MS);
    pollTimer = setInterval(() => { void poll(); }, POLL_MS);
    void poll();
  }

  function stop(): void {
    if (!running) return;
    running = false;
    gen++;
    polling = false;
    off?.(); off = null;
    if (tickTimer !== null) { clearInterval(tickTimer); tickTimer = null; }
    if (pollTimer !== null) { clearInterval(pollTimer); pollTimer = null; }
    s = createVizState(now());
    mains.clear();
    local.clear();
    collapsed = false;
    showAll = false;
    onChange();
  }

  async function answer(id: string, choice: AskChoice): Promise<boolean> {
    if (!running) return false;
    const a = find(id);
    if (!a) return false;
    const st = stateOf(id);
    if (st.busy) return false;
    const plan = planAnswer(a, choice);
    if (plan.via === "none") { st.error = plan.reason; onChange(); return false; }
    st.busy = true;
    st.error = null;
    onChange();
    const g = gen;
    let ok = false;
    let open: LaneAnswerView["pendingApproval"];
    try {
      if (plan.via === "main") { d.respondMain(id, plan.optionId); ok = true; }
      else { const r = await d.fleetAnswer(plan.laneId, plan.askId, plan.allow, plan.scope); ok = r?.ok === true; if (r?.changed) open = r.pendingApproval; }
    } catch { ok = false; }
    if (g !== gen) return ok;
    if (ok) {
      resolveApproval(s, id);
      mains.delete(id);
      local.delete(id);
    } else if (open) {
      st.busy = false; // the engine may give the same request back: its card answers again
      askPress.changed();
      applyEvent(s, { source: a.node, origin: "chat", e: { type: "permission", ...open } }, now());
      settle();
      const shown = s.nodes.get(a.node)?.approvals[0];
      if (shown) stateOf(shown.id).error = ASK_CHANGED;
    } else {
      st.busy = false;
      st.error = a.node === HUB_ID ? NOT_HERE_MAIN : NOT_HERE_LANE;
    }
    onChange();
    return ok;
  }

  async function explain(id: string): Promise<void> {
    if (!running) return;
    const a = find(id);
    if (!a || a.type !== "exec") return;
    const st = stateOf(id);
    if (st.explain !== "idle") return;
    st.explain = "busy";
    onChange();
    const g = gen;
    let text: string | null = null;
    try {
      const r = await d.explainCommand(a.summary);
      if (r?.ok && typeof r.text === "string" && r.text.trim()) text = r.text.trim();
    } catch { text = null; }
    if (g !== gen) return;
    st.explain = text ? "done" : "failed";
    st.explained = text ?? NO_EXPLANATION;
    onChange();
  }

  function probe(): KgwAsksProbe {
    if (!running) return { started: false, collapsed: false, count: 0, shown: [], asks: [] };
    const t = now();
    const list = pendingApprovals(s);
    return {
      started: true,
      collapsed,
      count: list.length,
      shown: shownIds(list.map((a) => a.id), collapsed, showAll),
      asks: list.map((a) => {
        const l = local.get(a.id);
        return { ...viewOf(a), expiresIn: Math.max(0, a.expiresAt - t), busy: l?.busy ?? false, error: l?.error ?? null, explained: l?.explained ?? null };
      }),
    };
  }

  return {
    start, stop, probe, answer, tick, poll, explain,
    explainState: (id) => local.get(id)?.explain ?? "idle",
    toggleCollapse() { collapsed = !collapsed; onChange(); },
    toggleMore() { showAll = !showAll; onChange(); },
  };
}

// --------------------------------------------------------------------------------------------- the stack

const q = <T extends HTMLElement>(root: ParentNode, sel: string): T | null => root.querySelector<T>(sel);

function previewHtml(v: KgwAskView): string {
  if (v.type === "exec") return `<div class="kgw-ask-cmd kgw-ask-clamp" data-ask-clamp>${esc(v.summary)}</div>`;
  if (v.type === "egress") {
    const full = v.url ?? v.summary;
    const host = hostOf(full);
    if (host) return `<div class="kgw-ask-host">${esc(host)}</div><div class="kgw-ask-url kgw-ask-clamp" data-ask-clamp>${esc(full)}</div>`;
  }
  return `<div class="kgw-ask-sum kgw-ask-clamp" data-ask-clamp>${esc(v.summary)}</div>`;
}

function buildCard(v: KgwAskView): HTMLElement {
  const card = document.createElement("article");
  card.className = "kgw-ask";
  card.dataset.kgwAsk = v.id;
  card.dataset.type = v.type;
  if (v.danger) card.dataset.danger = "";
  card.setAttribute("aria-label", `Approval request from ${v.agent}`);
  const note = dangerNote(v);
  const long = isLongPreview(v.type === "egress" ? v.url ?? v.summary : v.summary);
  card.innerHTML = `
    <div class="kgw-ask-r1"><b class="kgw-ask-agent" data-ask-agent></b><span class="kgw-ask-model" data-ask-model></span><span class="kgw-ask-chip">${esc(TYPE_LABEL[v.type])}</span></div>
    <div class="kgw-ask-r2"><span class="kgw-ask-tool" data-ask-tool></span><span class="kgw-ask-timer" data-ask-timer></span></div>
    <div class="kgw-ask-pv">${previewHtml(v)}</div>
    ${long ? `<div class="kgw-ask-fullrow"><button type="button" class="btn-mini kgw-ask-fullbtn" data-kgw-ask-act="full" aria-expanded="false"><span>Show all</span></button></div>` : ""}
    ${v.reason ? `<div class="kgw-ask-why">Why: ${esc(v.reason)}</div>` : ""}
    ${v.program ? `<div class="kgw-ask-prog">Program: ${esc(v.program)}</div>` : ""}
    ${note ? `<div class="kgw-ask-danger">${esc(note)}</div>` : ""}
    ${v.type === "exec" ? `<div class="kgw-ask-exrow"><button type="button" class="btn-mini kgw-ask-explainbtn" data-kgw-ask-act="explain"><span>Explain</span></button></div>
    <div class="kgw-ask-explain" data-ask-explain hidden><div class="kgw-ask-explain-h">AI explanation, check it</div><div class="kgw-ask-explain-t" data-ask-explain-text></div></div>` : ""}
    <div class="kgw-ask-err" role="alert" data-ask-err hidden></div>
    <div class="kgw-ask-acts">
      <button type="button" class="btn-mini kgw-ask-btn kgw-ask-once" data-kgw-ask-act="once">${icon("check", 13)}<span>Allow once</span></button>
      ${v.canAlways ? `<button type="button" class="btn-mini kgw-ask-btn" data-kgw-ask-act="always"><span>${v.lane ? "Allow for this session" : "Always allow"}</span></button>` : ""}
      <button type="button" class="btn-mini danger kgw-ask-btn" data-kgw-ask-act="deny">${icon("close", 13)}<span>Deny</span></button>
    </div>`;
  return card;
}

const setText = (e: HTMLElement | null, text: string): void => {
  if (e && e.textContent !== text) { e.textContent = text; e.title = text; }
};

export function createKgwAsks(d: KgwAsksDeps): KgwAsks {
  const { stage, ...rest } = d;
  let root: HTMLElement | null = null;
  let ro: ResizeObserver | null = null;
  const cards = new Map<string, HTMLElement>();
  const full = new Set<string>(); // cards whose long preview is shown whole

  function sizeVar(): void {
    const h = root && !root.hidden ? root.getBoundingClientRect().height : 0;
    stage.style.setProperty("--kgw-asks-h", h > 0 ? `${Math.ceil(h) + 8}px` : "0px");
  }

  function updateCard(card: HTMLElement, a: KgwAsksProbe["asks"][number]): void {
    setText(q(card, "[data-ask-agent]"), a.agent);
    setText(q(card, "[data-ask-model]"), a.model);
    setText(q(card, "[data-ask-tool]"), a.tool);
    const timer = q(card, "[data-ask-timer]");
    if (timer) {
      const t = `Auto-deny in ${fmtLeft(a.expiresIn)}`;
      if (timer.textContent !== t) timer.textContent = t;
    }
    // busy: the buttons are disabled; a button that had focus gets it back when the answer did not go
    const was = card.dataset.busy === "1";
    if (a.busy && !was) {
      const ae = document.activeElement;
      if (ae instanceof HTMLElement && card.contains(ae) && ae.dataset.kgwAskAct) card.dataset.refocus = ae.dataset.kgwAskAct;
    }
    card.dataset.busy = a.busy ? "1" : "0";
    card.setAttribute("aria-busy", a.busy ? "true" : "false");
    for (const act of ["once", "always", "deny"]) {
      const b = q<HTMLButtonElement>(card, `[data-kgw-ask-act="${act}"]`);
      if (b && b.disabled !== a.busy) b.disabled = a.busy;
    }
    if (!a.busy && was) {
      const act = card.dataset.refocus;
      delete card.dataset.refocus;
      if (act) q<HTMLButtonElement>(card, `[data-kgw-ask-act="${act}"]`)?.focus({ preventScroll: true });
    }
    const err = q(card, "[data-ask-err]");
    if (err) {
      if (a.error) { if (err.textContent !== a.error) err.textContent = a.error; err.hidden = false; } else { err.hidden = true; }
    }
    // explain (commands only)
    const ex = core.explainState(a.id);
    const exBtn = q<HTMLButtonElement>(card, '[data-kgw-ask-act="explain"]');
    if (exBtn) {
      exBtn.disabled = ex !== "idle";
      const lab = exBtn.querySelector("span");
      const text = ex === "busy" ? "Explaining..." : "Explain";
      if (lab && lab.textContent !== text) lab.textContent = text;
      exBtn.hidden = ex === "done" || ex === "failed";
    }
    const exBox = q(card, "[data-ask-explain]");
    if (exBox) {
      exBox.hidden = ex === "idle" || ex === "busy";
      setText(q(exBox, "[data-ask-explain-text]"), a.explained ?? "");
      exBox.classList.toggle("failed", ex === "failed");
    }
    // the long preview's toggle
    const open = full.has(a.id);
    q(card, "[data-ask-clamp]")?.classList.toggle("is-full", open);
    const fb = q(card, '[data-kgw-ask-act="full"]');
    if (fb) {
      fb.setAttribute("aria-expanded", open ? "true" : "false");
      setText(fb.querySelector("span"), open ? "Show less" : "Show all");
    }
  }

  function render(): void {
    const r = root;
    if (!r) return;
    const p = core.probe();
    r.hidden = p.count === 0;
    r.dataset.collapsed = p.collapsed ? "true" : "false";
    setText(q(r, "[data-ask-title]"), p.count === 1 ? "1 agent needs you" : `${p.count} agents need you`);
    const tg = q(r, '[data-kgw-ask-act="collapse"]');
    if (tg) {
      tg.setAttribute("aria-expanded", p.collapsed ? "false" : "true");
      tg.setAttribute("aria-label", p.collapsed ? "Show the agent asks" : "Hide the agent asks");
    }
    const list = q(r, "[data-ask-list]");
    if (list) {
      const byId = new Map(p.asks.map((a) => [a.id, a] as const));
      for (const [id, card] of cards) {
        if (p.shown.includes(id)) continue;
        card.remove();
        cards.delete(id);
      }
      for (const id of full) if (!byId.has(id)) full.delete(id);
      p.shown.forEach((id, i) => {
        const a = byId.get(id);
        if (!a) return;
        let card = cards.get(id);
        if (!card) { card = buildCard(a); cards.set(id, card); }
        if (list.children[i] !== card) list.insertBefore(card, list.children[i] ?? null);
        updateCard(card, a);
      });
    }
    const more = q(r, '[data-kgw-ask-act="more"]');
    if (more) {
      const extra = p.count - SHOW_MAX;
      more.hidden = p.collapsed || extra <= 0;
      setText(more.querySelector("span"), p.shown.length > SHOW_MAX ? "Show fewer" : `+${extra} more`);
    }
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    const btn = t?.closest<HTMLButtonElement>("[data-kgw-ask-act]");
    if (!btn || btn.disabled) return;
    const act = btn.dataset.kgwAskAct;
    const id = btn.closest<HTMLElement>("[data-kgw-ask]")?.dataset.kgwAsk ?? "";
    if (act === "collapse") core.toggleCollapse();
    else if (act === "more") core.toggleMore();
    else if (act === "once" || act === "always" || act === "deny") { if (id && !askPress.clickHeld()) void core.answer(id, act); }
    else if (act === "explain") { if (id) void core.explain(id); }
    else if (act === "full") {
      if (!id) return;
      if (full.has(id)) full.delete(id); else full.add(id);
      render();
    }
  }

  function mount(): HTMLElement {
    const r = document.createElement("section");
    r.className = "kgw-asks";
    r.hidden = true;
    r.setAttribute("role", "region");
    r.setAttribute("aria-label", "Agents waiting for your approval");
    r.innerHTML = `
      <div class="kgw-asks-pill">
        <span class="kgw-asks-dot" aria-hidden="true"></span>
        <span class="kgw-asks-title" data-ask-title aria-live="polite"></span>
        <button type="button" class="btn-mini btn-icon kgw-asks-toggle" data-kgw-ask-act="collapse" aria-expanded="true" aria-label="Hide the agent asks">${icon("chevronDown", 14)}</button>
      </div>
      <div class="kgw-asks-list" data-ask-list></div>
      <button type="button" class="btn-mini kgw-asks-more" data-kgw-ask-act="more" hidden><span></span></button>`;
    r.addEventListener("click", onClick);
    // keys pressed on its buttons stay with it (the world walks on letters and Enter); Esc goes on to the world
    r.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
    return r;
  }

  const core = createAsksCore(rest, render);

  return {
    start() {
      if (root) return;
      root = mount();
      stage.appendChild(root);
      ro = new ResizeObserver(sizeVar);
      ro.observe(root);
      core.start();
    },
    stop() {
      core.stop();
      ro?.disconnect(); ro = null;
      root?.remove(); root = null;
      cards.clear();
      full.clear();
      stage.style.removeProperty("--kgw-asks-h");
    },
    probe: () => core.probe(),
    answer: (id, choice) => core.answer(id, choice),
  };
}
