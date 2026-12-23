// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/settings_path.ts - how settings changes travel when another program owns the settings file.
//
// One program writes lucid-gui.json: the owner. Every other one sends it the difference (a change per setting, with
// the old and the new value) and shows its own change until the owner has answered. This file holds the protocol: what
// a change is, the owner's route, and the sender's queue. settings_store.ts holds the file. Off unless
// LUCID_SETTINGS_ROLE is set; docs/parity/settings-path.md is the specification both languages are built from.

import { AsyncLocalStorage } from "node:async_hooks";
import { randomUUID } from "node:crypto";
import { request } from "node:http";
import { isDeepStrictEqual } from "node:util";
import { tokenValid } from "./origin_guard.ts";

export const SETTINGS_CHANGE_ROUTE = "/internal/settings/change";
export const SETTINGS_TOKEN_HEADER = "x-lucid-internal";

/** `from` or `to` missing: the setting is not in the file before, or after. */
export interface SettingsChange { path: string[]; from?: unknown; to?: unknown }
export interface ChangeMessage { v: 1; id: string; expires: number; changes: SettingsChange[]; credentials?: true }
export type ChangeResult = { result: "done" } | { result: "changed" | "expired" | "invalid" | "failed"; error: string };

/** Settings that are a map from an id to a value: each entry is a setting of its own. Everything else changes whole,
 *  so fields that belong together (an endpoint and its key reference) never come from two sides. */
export const SETTINGS_MAPS: ReadonlySet<string> = new Set(["accounts", "activeAccount", "judgeFailures", "sessionModes", "ttsVoices", "uiPrefs", "workspaceSetupAsked"]);
/** What the engine writes down for itself. No user waits for it, so it may arrive late. */
export const SETTINGS_NOTES: ReadonlySet<string> = new Set(["judgeFailures", "lastModel", "modelsSeen", "oauthMemory"]);

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => !!v && typeof v === "object" && !Array.isArray(v);
const own = (o: unknown, k: string): unknown => (isObj(o) && Object.hasOwn(o, k) ? o[k] : undefined);

/** The changes that turn `before` into `after`. Both are plain JSON objects without secrets. */
export function diffSettings(before: object, after: object): SettingsChange[] {
  const out: SettingsChange[] = [];
  const add = (path: string[], from: unknown, to: unknown): void => {
    if (!isDeepStrictEqual(from, to)) out.push({ path, ...(from === undefined ? {} : { from }), ...(to === undefined ? {} : { to }) });
  };
  for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const from = own(before, key), to = own(after, key);
    const entries = SETTINGS_MAPS.has(key) && isObj(to) && (from === undefined || isObj(from)) ? new Set([...Object.keys(from ?? {}), ...Object.keys(to)]) : null;
    if (entries?.size) for (const id of entries) add([key, id], own(from, id), own(to, id));
    else add([key], from, to);
  }
  return out;
}

/** The value `path` names in `s`; undefined when it is not there. */
export function settingAt(s: object, path: readonly string[]): unknown {
  return path.reduce<unknown>((o, k) => own(o, k), s);
}

/** Put the new values into `s` (mutates). A changed map entry moves to the end: the order of `sessionModes` is its age. */
export function applySettings(s: object, changes: readonly SettingsChange[]): void {
  for (const { path, to } of changes) {
    const [key, id] = path as [string, string?];
    let target = s as Obj;
    if (id !== undefined) {
      if (!isObj(own(target, key))) { if (to === undefined) continue; target[key] = {}; }
      target = target[key] as Obj;
      delete target[id];
    }
    const name = id ?? key;
    if (to === undefined) delete target[name]; else target[name] = structuredClone(to);
  }
}

function parseMessage(raw: unknown): ChangeMessage | string {
  if (!isObj(raw) || raw.v !== 1) return "unknown message version";
  if (typeof raw.id !== "string" || !raw.id || raw.id.length > 64) return "no message id";
  if (typeof raw.expires !== "number" || !Number.isFinite(raw.expires)) return "no expiry";
  if (!Array.isArray(raw.changes)) return "no changes";
  for (const c of raw.changes as unknown[]) {
    const path = own(c, "path");
    if (!Array.isArray(path) || !path.every((k) => typeof k === "string" && k !== "" && k !== "__proto__")) return "a change without a path";
    if (path.length !== 1 && !(path.length === 2 && SETTINGS_MAPS.has(path[0]))) return `not a setting: ${path.join(".").slice(0, 80)}`;
  }
  return raw as unknown as ChangeMessage;
}

// ── the owner ─────────────────────────────────────────────────────────────────────────────────────────

export interface OwnerDeps {
  token: string;
  /** Compare and write, in one go and without giving up control (settings_store.applySent). */
  apply(changes: SettingsChange[]): ChangeResult;
  /** Keys, AskSage or embeddings changed: runs before the answer. */
  credentials(): void | Promise<void>;
}
const STATUS: Record<ChangeResult["result"], number> = { done: 200, changed: 409, expired: 410, invalid: 400, failed: 500 };
const touchesCredentials = (c: SettingsChange): boolean => /^(asksage|embeddings$)/.test(c.path[0]!);

/** The owner's route. Answers a message it has already decided with the same answer. */
export function settingsOwner(deps: OwnerDeps): (req: Request) => Promise<Response> {
  const decided = new Map<string, ChangeResult>();
  const reply = (r: ChangeResult): Response => Response.json({ v: 1, ...r }, { status: STATUS[r.result] });
  return async (req) => {
    if (!tokenValid(req.headers.get(SETTINGS_TOKEN_HEADER), deps.token)) return new Response("forbidden", { status: 403 });
    if (req.method !== "POST") return new Response("method not allowed", { status: 405 });
    const msg = parseMessage(await req.json().catch(() => null));
    if (typeof msg === "string") return reply({ result: "invalid", error: msg });
    const known = decided.get(msg.id);
    if (known) return reply(known);
    // From here to the write nothing else runs, so a change is either on disk before it expires or never.
    if (Date.now() > msg.expires) return reply({ result: "expired", error: "the change arrived too late" });
    let r: ChangeResult;
    try { r = deps.apply(msg.changes); } catch (e) { return reply({ result: "failed", error: String((e as Error)?.message ?? e).slice(0, 300) }); }
    decided.set(msg.id, r);
    if (decided.size > 256) decided.delete(decided.keys().next().value!);
    if (r.result === "done" && (msg.credentials || msg.changes.some(touchesCredentials))) {
      try { await deps.credentials(); } catch (e) { console.error(`[settings] credentials were not reloaded: ${String((e as Error)?.message ?? e).slice(0, 200)}`); }
    }
    return reply(r);
  };
}

// ── the sender ────────────────────────────────────────────────────────────────────────────────────────

export interface SenderDeps {
  url: string;
  token: string;
  /** The Host header, when the owner expects another one than the address (it sits behind a public port). */
  host?: string;
  /** How long a change the user waits for is tried. */
  waitMs: number;
  /** Whether the file already holds the new values. */
  landed(changes: readonly SettingsChange[]): boolean;
}

export const SETTINGS_ELSEWHERE = "This setting was changed elsewhere in the meantime. Nothing was saved; look at the current value and try again.";
export const SETTINGS_OWNER_DOWN = "The setting was not saved: the part of LUCID that keeps the settings did not answer. The old value is still in place. Try again.";
/** The owner may answer this long after a change has expired: it was then decided in time. */
const LATE_MS = 1000;
const RETRY_MS = 100;
const NOTE_RETRY_MS = 1000;

interface Item { id: string; at: number; changes: SettingsChange[]; credentials?: true; sent: boolean; settle(error: string | null): void }

/** One POST. Never through a proxy, which fetch() would use for loopback too. Rejects when there is no answer. */
function post(deps: SenderDeps, msg: ChangeMessage, timeoutMs: number): Promise<ChangeResult> {
  const body = Buffer.from(JSON.stringify(msg));
  const u = new URL(deps.url);
  return new Promise((resolve, reject) => {
    const req = request({
      hostname: u.hostname, port: u.port, path: u.pathname, method: "POST", agent: false,
      headers: { host: deps.host ?? u.host, "content-type": "application/json", "content-length": body.length, [SETTINGS_TOKEN_HEADER]: deps.token },
    }, (res) => {
      const parts: Buffer[] = [];
      res.on("data", (d: Buffer) => parts.push(d));
      res.on("error", reject);
      res.on("end", () => {
        clearTimeout(timer);
        try {
          const r = JSON.parse(Buffer.concat(parts).toString("utf8")) as ChangeResult & { v?: unknown };
          if (r.v !== 1 || !Object.hasOwn(STATUS, r.result)) throw new Error("not an answer");
          resolve(r);
        } catch { reject(new Error(`status ${res.statusCode}`)); }
      });
    });
    const timer = setTimeout(() => req.destroy(new Error("no answer in time")), timeoutMs);
    req.on("error", (e) => { clearTimeout(timer); reject(e); });
    req.end(body);
  });
}

/** The changes one HTTP request made that are still open. */
interface RequestScope { open: Promise<string | null>[] }

export class SettingsSender {
  readonly #deps: SenderDeps;
  readonly #user: Item[] = [];
  readonly #notes: Item[] = [];
  readonly #busy = { user: false, notes: false };
  readonly #scope = new AsyncLocalStorage<RequestScope>();
  readonly #background = new Set<Promise<string | null>>();
  #lastAnswer = 0;
  /** Goes up whenever open() changes. */
  version = 0;

  constructor(deps: SenderDeps) { this.#deps = deps; }

  /** Changes made here that the owner has not answered, oldest first. */
  open(): SettingsChange[] { return [...this.#user, ...this.#notes].flatMap((i) => i.changes); }

  /** Send what one save changed. Notes go one by one beside it: none may hold up or fail the user's change. */
  send(changes: readonly SettingsChange[]): void {
    const user = changes.filter((c) => !SETTINGS_NOTES.has(c.path[0]!));
    if (user.length) this.#track(this.#push(this.#user, user));
    for (const c of changes) if (SETTINGS_NOTES.has(c.path[0]!)) this.#note(c);
  }

  /** Tell the owner that keys in the vault changed. They are saved already, so this never fails the request; the
   *  request only waits for it a while, so that the next message to an agent uses the new key. */
  credentialsChanged(): void {
    const queued = this.#notes.find((i) => i.credentials && !i.sent);
    if (queued) return;
    const told = this.#push(this.#notes, [], true);
    const scope = this.#scope.getStore();
    if (!scope) return;
    const { promise, resolve } = Promise.withResolvers<string | null>();
    const timer = setTimeout(() => resolve(null), this.#deps.waitMs);
    void told.then(() => { clearTimeout(timer); resolve(null); });
    scope.open.push(promise);
  }

  /** Run a request handler; the first error of the changes it made, or null once all of them are on disk. */
  async request<T>(handler: () => Promise<T>): Promise<{ value: T; error: string | null }> {
    const scope: RequestScope = { open: [] };
    return this.#scope.run(scope, async () => ({ value: await handler(), error: await firstError(scope.open) }));
  }

  /** Wait for the changes made so far (by this request, or by the background); throws when one was not saved. */
  async saved(): Promise<void> {
    const scope = this.#scope.getStore();
    const error = await firstError(scope ? scope.open : [...this.#background]);
    if (error) throw new Error(error);
  }

  #track(done: Promise<string | null>): void {
    const scope = this.#scope.getStore();
    if (scope) { scope.open.push(done); return; }
    this.#background.add(done);
    void done.then((error) => { this.#background.delete(done); if (error) console.error(`[settings] ${error}`); });
  }

  #push(queue: Item[], changes: SettingsChange[], credentials?: true): Promise<string | null> {
    const { promise, resolve } = Promise.withResolvers<string | null>();
    queue.push({ id: randomUUID(), at: Date.now(), changes, ...(credentials ? { credentials } : {}), sent: false, settle: resolve });
    this.version++;
    if (queue === this.#user) void this.#runUser(); else void this.#runNotes();
    return promise;
  }

  #note(c: SettingsChange): void {
    const key = c.path.join("\0");
    const queued = this.#notes.find((i) => !i.sent && i.changes[0]?.path.join("\0") === key)?.changes;
    if (!queued) { void this.#push(this.#notes, [c]); return; }
    // Only the newest value counts; the old value stays the one the owner's file has.
    const first = queued[0]!;
    queued[0] = { path: c.path, ...("from" in first ? { from: first.from } : {}), ...("to" in c ? { to: c.to } : {}) };
    this.version++;
  }

  #finish(queue: Item[], error: string | null): void {
    const item = queue.shift()!;
    this.version++;
    item.settle(error);
  }

  async #runUser(): Promise<void> {
    if (this.#busy.user) return;
    this.#busy.user = true;
    for (let item; (item = this.#user[0]);) this.#finish(this.#user, await this.#deliver(item));
    this.#busy.user = false;
  }

  /** Try one change until it is decided or its time is up. The time starts when it was made, or when the owner last
   *  answered: a long queue that moves is no failure, and behind a dead owner nobody waits twice. */
  async #deliver(item: Item): Promise<string | null> {
    const expires = Math.max(item.at, this.#lastAnswer) + this.#deps.waitMs;
    let failure = SETTINGS_OWNER_DOWN;
    for (let now; (now = Date.now()) < expires;) {
      item.sent = true;
      let r: ChangeResult | null = null;
      try { r = await post(this.#deps, { v: 1, id: item.id, expires, changes: item.changes }, expires - now + LATE_MS); } catch { /* no answer: again, same id */ }
      if (r) this.#lastAnswer = Date.now();
      if (r?.result === "done") return null;
      if (r?.result === "changed") return SETTINGS_ELSEWHERE;
      if (r?.result === "invalid") return `The setting was not saved: ${r.error}.`;
      if (r?.result === "failed") failure = `The setting was not saved: ${r.error}`;
      await pause(RETRY_MS);
    }
    // Written, but the answer was lost: the file is the truth.
    try { if (item.sent && this.#deps.landed(item.changes)) return null; } catch { /* unreadable: not known to be saved */ }
    return failure;
  }

  async #runNotes(): Promise<void> {
    if (this.#busy.notes) return;
    this.#busy.notes = true;
    for (let item; (item = this.#notes[0]);) {
      item.sent = true;
      let r: ChangeResult | null = null;
      try {
        r = await post(this.#deps, { v: 1, id: item.id, expires: Date.now() + this.#deps.waitMs, changes: item.changes, ...(item.credentials ? { credentials: true } : {}) }, this.#deps.waitMs + LATE_MS);
      } catch { /* the owner is down: later */ }
      if (r && r.result !== "failed" && r.result !== "expired") {
        if (r.result !== "done") console.error(`[settings] a note was not kept (${item.changes.map((c) => c.path.join(".")).join(", ")}): ${r.error}`);
        this.#finish(this.#notes, r.result === "done" ? null : r.error);
        continue;
      }
      await pause(NOTE_RETRY_MS, true);
    }
    this.#busy.notes = false;
  }
}

function pause(ms: number, background = false): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>();
  const t = setTimeout(resolve, ms);
  if (background) t.unref?.();
  return promise;
}

/** Wait for everything in `open` (and what is added meanwhile) and empty it. */
async function firstError(open: Promise<string | null>[]): Promise<string | null> {
  let error: string | null = null;
  while (open.length) error = (await open.shift()!) ?? error;
  return error;
}
