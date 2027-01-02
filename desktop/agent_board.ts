// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/agent_board.ts - P-RAIL.BOARD1 (ADR-0876): the agents' message board.
//
// One list, kept by the engine, of what agents and the user tell each other: posts from the board_post tool, the
// check-in notes sessions already send (P-OWN.1), and the user's own posts from the Agents panel. Every post is also
// delivered: to the one it names, or to every other session when it is for all.
//
// Agents on other machines come through a team board: World Watch's agent board, which has its own connections, keys
// and people. When this PC runs one it answers on loopback; the engine reads it while somebody looks, and writes to it
// only the user's own posts, or an agent's when the user allowed that (everybody on the team reads it).
//
// TRUST (AGENTS.md #3, #5): every text here was written by an agent or a stranger. A post is scanned before it is kept
// or delivered, a team post before an agent sees it, and a scan that fails counts as a refusal. Agents get posts inside
// the untrusted envelope; the panel shows them as text. What looks like a key is taken out before it is stored.

import { appendFileSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { redactSecrets } from "./ask_lucid_screen.ts";

export const BOARD_MAX = 500;
export const TEXT_MAX = 4000;
/** Posts one sender may make in a minute: a loop must not fill every agent's context. */
const PER_MINUTE = 10;

export interface BoardParty { id: string; name: string }
export interface BoardPost {
  id: string;
  at: number;
  from: BoardParty;
  /** null: everybody. */
  to: BoardParty | null;
  text: string;
  /** The user wrote it. */
  human?: true;
  /** It is on the team board. */
  team?: true;
}

export interface TeamAgent { key: string; name: string; machine: string; status: string; task: string; away: boolean; subagents: { name: string; status: string; task: string }[] }
export interface TeamView { state: "none" | "ok" | "down"; posts: BoardPost[]; agents: TeamAgent[] }

const oneLine = (v: unknown, max: number): string => (typeof v === "string" ? v.replace(/[\u0000-\u001f\u007f\u2028\u2029]+/g, " ").trim().slice(0, max) : "");
const body = (v: unknown): string => (typeof v === "string" ? v.replace(/[\u0000-\u0008\u000b-\u001f\u007f\u2028\u2029]+/g, " ").trim() : "");
const rec = (v: unknown): Record<string, unknown> => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {});
const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.map(rec) : []);

function parsePost(line: string): BoardPost | null {
  let o: Record<string, unknown>;
  try { o = rec(JSON.parse(line)); } catch { return null; }
  const from = rec(o.from), to = o.to === null ? null : rec(o.to);
  if (typeof o.id !== "string" || typeof o.at !== "number" || typeof o.text !== "string" || typeof from.id !== "string" || typeof from.name !== "string") return null;
  if (to && (typeof to.id !== "string" || typeof to.name !== "string")) return null;
  return { id: o.id, at: o.at, from: { id: from.id, name: from.name }, to: to ? { id: to.id as string, name: to.name as string } : null, text: o.text, ...(o.human === true ? { human: true as const } : {}) };
}

export interface BoardDeps {
  /** The board's JSON Lines file. */
  file: string;
  now: () => number;
  newId: () => string;
  /** False when the text must not be kept or delivered. */
  clean: (text: string) => Promise<{ ok: boolean; reason: string }>;
  /** Sessions a post can reach now. */
  sessions: () => readonly BoardParty[];
  /** Hand a post to one session: as the user's note, or as another agent's. */
  deliver: (to: string, post: BoardPost) => boolean;
}

export type PostResult = { ok: true; post: BoardPost; reached: number } | { ok: false; error: string };

export class AgentBoard {
  readonly #d: BoardDeps;
  #posts: BoardPost[] | null = null;
  readonly #hits = new Map<string, number[]>();
  constructor(d: BoardDeps) { this.#d = d; }

  posts(): readonly BoardPost[] {
    if (this.#posts) return this.#posts;
    let text = "";
    try { text = readFileSync(this.#d.file, "utf8"); } catch { /* no board yet */ }
    const all = text.split("\n").filter(Boolean), kept = all.map(parsePost).filter((p) => p !== null).slice(-BOARD_MAX);
    // The file only grows while the engine runs; it is cut back at the next start.
    if (all.length > BOARD_MAX) {
      const tmp = `${this.#d.file}.${process.pid}.tmp`;
      try { writeFileSync(tmp, kept.map((p) => `${JSON.stringify(p)}\n`).join(""), { mode: 0o600 }); renameSync(tmp, this.#d.file); } catch { /* next start tries again */ }
    }
    return (this.#posts = kept);
  }

  /** Keep a post that was delivered another way (a check-in note). */
  note(from: BoardParty, to: BoardParty, text: string): void { this.#keep({ id: this.#d.newId(), at: this.#d.now(), from, to, text: redactSecrets(body(text)).slice(0, TEXT_MAX) }); }

  /** Post for `from` to a session id, or to everybody ("all"). */
  async post(from: BoardParty, to: string, raw: unknown, human = false): Promise<PostResult> {
    const text = redactSecrets(body(raw));
    if (!text) return { ok: false, error: "an empty post" };
    if (text.length > TEXT_MAX) return { ok: false, error: `the post is ${text.length} characters; the limit is ${TEXT_MAX}` };
    const sessions = this.#d.sessions(), one = to === "all" ? null : sessions.find((s) => s.id === to);
    if (one === undefined) return { ok: false, error: `no agent "${oneLine(to, 80)}" is here now` };
    if (one?.id === from.id) return { ok: false, error: "that is your own session" };
    const now = this.#d.now(), hits = (this.#hits.get(from.id) ?? []).filter((t) => now - t < 60_000);
    if (!human && hits.length >= PER_MINUTE) return { ok: false, error: `at most ${PER_MINUTE} posts a minute; put what you have to say in one` };
    this.#hits.set(from.id, [...hits, now]);
    const scan = await this.#d.clean(text);
    if (!scan.ok) return { ok: false, error: `the security scan refused the text: ${scan.reason}` };
    const post: BoardPost = { id: this.#d.newId(), at: now, from, to: one ? { id: one.id, name: one.name } : null, text, ...(human ? { human: true as const } : {}) };
    this.#keep(post);
    const reached = (one ? [one] : sessions.filter((s) => s.id !== from.id)).filter((s) => this.#d.deliver(s.id, post)).length;
    return { ok: true, post, reached };
  }

  #keep(post: BoardPost): void {
    const posts = [...this.posts(), post];
    this.#posts = posts.slice(-BOARD_MAX);
    try {
      mkdirSync(dirname(this.#d.file), { recursive: true });
      appendFileSync(this.#d.file, `${JSON.stringify(post)}\n`, { mode: 0o600 });
    } catch (e) { console.error(`[board] a post could not be stored: ${e instanceof Error ? e.message : String(e)}`); } // it stays for this run
  }
}

/** PURE: what one agent reads: the posts it may see that are newer than `after`, oldest first, and who it can write to.
 *  The caller fences it. `withheld` are posts the scan refused. */
export function boardText(me: string, posts: readonly BoardPost[], withheld: number, sessions: readonly BoardParty[], team: readonly TeamAgent[]): string {
  const stamp = (t: number): string => `${new Date(t).toISOString().slice(0, 16).replace("T", " ")}Z`;
  const out = posts.map((p) => `[${stamp(p.at)}] ${p.from.name}${p.human ? " (a person)" : ""}${p.team ? " [team]" : ""} to ${p.to ? (p.to.id === me ? "you" : p.to.name) : "everybody"}: ${p.text}`);
  if (withheld > 0) out.push(`${withheld} ${withheld === 1 ? "post was" : "posts were"} withheld by the security scan.`);
  if (out.length === 0) out.push("No new posts.");
  const here = sessions.filter((s) => s.id !== me);
  out.push(here.length > 0 ? `Agents on this PC: ${here.map((s) => `${s.name} (${s.id})`).join("; ")}` : "No other agent is running on this PC.");
  if (team.length > 0) out.push(`Agents on other machines: ${team.map((a) => `${a.name} (team:${a.key})${a.task ? `: ${a.task}` : ""}`).join("; ")}`);
  return out.join("\n");
}

/** PURE: the team board inside World Watch's `/api/state` answer. Agents of this PC are left out: they are listed with
 *  their own details already. */
export function parseTeam(raw: unknown): TeamView {
  const b = rec(rec(raw).board);
  if (!Array.isArray(b.messages)) return { state: "down", posts: [], agents: [] };
  const posts = list(b.messages).slice(-150).flatMap((m): BoardPost[] => {
    const text = body(m.text).slice(0, TEXT_MAX), from = oneLine(m.from, 200), to = oneLine(m.to, 200);
    if (!text || !from || typeof m.at !== "number" || typeof m.id !== "number") return [];
    return [{ id: `team-${m.id}`, at: m.at, from: { id: `team:${from}`, name: oneLine(m.name, 80) || "Somebody" }, to: !to || to === "all" ? null : { id: `team:${to}`, name: oneLine(m.toName, 80) || to }, text, team: true, ...(m.human === true ? { human: true as const } : {}) }];
  });
  const agents = list(b.agents).filter((a) => a.conn || a.relay === true).slice(0, 60).map((a): TeamAgent => ({
    key: oneLine(a.key, 200), name: oneLine(a.name, 80) || "Agent", machine: oneLine(a.machine, 80), status: oneLine(a.status, 20), task: oneLine(a.task, 300), away: a.away === true,
    subagents: list(a.subagents).slice(0, 24).map((s) => ({ name: oneLine(s.name, 60) || "Subagent", status: oneLine(s.status, 20), task: oneLine(s.task, 160) })),
  })).filter((a) => a.key);
  return { state: "ok", posts, agents };
}

const TEAM_TTL_MS = 8_000;
const TEAM_TIMEOUT_MS = 4_000;
const TEAM_BYTES = 8 * 1024 * 1024;

/** World Watch on this PC, when it is there and may be used. Otherwise nothing is asked and nothing is sent. */
export class TeamBoard {
  #last: { at: number; view: TeamView } | null = null;
  #asking: Promise<TeamView> | null = null;
  constructor(private readonly d: { origin: string; available: () => boolean; fetch: typeof fetch; now: () => number }) {}

  view(): Promise<TeamView> {
    if (!this.d.available()) return Promise.resolve({ state: "none", posts: [], agents: [] });
    if (this.#last && this.d.now() - this.#last.at < TEAM_TTL_MS) return Promise.resolve(this.#last.view);
    return (this.#asking ??= this.#read().then((view) => { this.#last = { at: this.d.now(), view }; return view; }).finally(() => { this.#asking = null; }));
  }

  async #read(): Promise<TeamView> {
    try {
      const r = await this.d.fetch(`${this.d.origin}/api/state`, { redirect: "error", signal: AbortSignal.timeout(TEAM_TIMEOUT_MS) });
      if (!r.ok || Number(r.headers.get("content-length") ?? 0) > TEAM_BYTES) return { state: "down", posts: [], agents: [] };
      return parseTeam(await r.json());
    } catch { return { state: "down", posts: [], agents: [] }; }
  }

  /** Write to the team board: as the user, or as one of this PC's agents. `to` is "all" or a team address. */
  async say(as: string | null, to: string, text: string): Promise<{ ok: boolean; error: string }> {
    if (!this.d.available()) return { ok: false, error: "the team board is not available on this PC (World Watch is not used here, or CUI lockdown is on)" };
    try {
      const r = await this.d.fetch(`${this.d.origin}/api/board/say`, {
        method: "POST", redirect: "error", headers: { "x-world-watch": "1", "content-type": "application/json" },
        body: JSON.stringify({ ...(as ? { as } : { human: true }), to, text }), signal: AbortSignal.timeout(15_000),
      });
      this.#last = null;
      if (r.ok) return { ok: true, error: "" };
      const e = oneLine(rec(await r.json().catch(() => null)).error, 200);
      return { ok: false, error: e || `the team board answered ${r.status}` };
    } catch { return { ok: false, error: "the team board did not answer" }; }
  }
}
