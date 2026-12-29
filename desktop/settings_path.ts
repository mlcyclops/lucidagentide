// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/settings_path.ts - how settings changes travel when another program owns the settings file.
//
// One program writes lucid-gui.json: the owner. Every other one sends it the difference (a change per setting, with
// the old and the new value). This file holds the protocol: the lists of settings, what a change is, the owner's
// route, and the sender's queue. settings_store.ts holds the file. Off unless LUCID_SETTINGS_ROLE is set;
// docs/parity/settings-path.md is the specification both languages are built from.

import { AsyncLocalStorage } from "node:async_hooks";
import { randomUUID } from "node:crypto";
import { request } from "node:http";
import { tokenValid } from "./origin_guard.ts";
import type { GuiSettings } from "./settings_store.ts";

export const SETTINGS_CHANGE_ROUTE = "/internal/settings/change";
export const SETTINGS_TOKEN_HEADER = "x-lucid-internal";

/** `from` or `to` missing: the setting is not in the file before, or after. */
export interface SettingsChange { path: string[]; from?: unknown; to?: unknown }
export interface ChangeMessage { v: 1; id: string; expires: number; changes: SettingsChange[]; credentials?: true }
export type ChangeResult = { result: "done" } | { result: "changed" | "expired" | "invalid" | "failed"; error: string };

// ── the lists of settings (settings-path.md, "The settings") ──────────────────────────────────────────

/** What the owner does after a change from outside is written, as its own routes do. */
export type SettingsEffect = "env" | "credentials" | "restart" | "workspace" | "developer" | "archive" | "fleet" | "headroom" | "personal" | "wake";

/** Security settings, with what the owner does after a change. The new value counts only once the owner has confirmed
 *  it. A setting on neither list is one too, and then the owner does everything (UNLISTED). */
export const SECURITY_SETTINGS = {
  accounts: [],
  activeAccount: ["restart"],
  activeVoiceEndpointId: [],
  asksageBaseUrl: ["env", "restart"],
  asksageDatasets: ["env", "restart"],
  asksageOnly: ["restart"],
  asksagePersona: ["env", "restart"],
  asksageQueryModel: ["env", "restart"],
  attributionMode: [],
  checkerModel: [],
  chinaModelsAcknowledged: [],
  chosenModel: [],
  chosenModelSource: [],
  codeGraphAgent: ["restart"],
  collabIceUrls: [],
  collabPreferDirectP2P: [],
  collabPublicRelayOptIn: [],
  collabRelayUrl: [],
  collabTurnCredentialRef: [],
  collabTurnUsername: [],
  creatorEndpoints: ["credentials"],
  creatorTargets: ["credentials"],
  developerMode: ["developer", "restart"],
  dotsTtsModel: [],
  dotsTtsUrl: [],
  email: [],
  embeddings: ["credentials"],
  fleetAutoApprove: ["fleet"],
  fleetAutoRiskAcceptedAt: [],
  govconCui: [],
  headroomEnabled: ["headroom"],
  jobsExternalWake: ["wake"],
  judgmentProvider: ["restart"],
  localProviders: ["credentials"],
  mcpServers: ["restart"],
  perCallModel: ["restart"],
  personalAiExtract: [],
  personalScope: ["personal"],
  personalizationEnabled: ["personal"],
  rateLimitProbe: [],
  reportRepos: [],
  resultWindow: [],
  sandboxWindowsMode: ["restart"],
  sessionArchive: ["archive"],
  sessionModes: [],
  sttProvider: [],
  sttUrl: [],
  thirdPartyProvidersAcknowledged: [],
  ttsAutoSpeak: [],
  ttsConversation: [],
  ttsDigest: [],
  ttsProvider: [],
  vaultDestinations: [],
  voiceEndpoints: [],
  workspace: ["workspace"],
} as const satisfies Partial<Record<keyof GuiSettings, readonly SettingsEffect[]>>;
export const UNLISTED: readonly SettingsEffect[] = ["credentials", "restart"];

/** The sender shows its own change to one of these at once; the owner does nothing after it. */
export const ORDINARY_SETTINGS: ReadonlySet<string> = new Set([
  "asksageLimit", "judgeFailures", "lastModel", "modelsSeen", "oauthMemory", "recentWorkspaces", "theme", "tourSeen", "ttsReadAloudChosen", "ttsVoice",
  "ttsVoiceFavorites", "ttsVoices", "uiPrefs", "userRole", "username", "whatsNewSeen", "workspaceSetupAsked", "worldUpdatesAnnounced",
] satisfies (keyof GuiSettings)[]);

const isSecurity = (c: SettingsChange): boolean => !ORDINARY_SETTINGS.has(c.path[0]!);
/** Everything the owner does after `changes`. */
export function effectsOf(changes: readonly SettingsChange[]): Set<SettingsEffect> {
  const table: Record<string, readonly SettingsEffect[]> = SECURITY_SETTINGS;
  return new Set(changes.filter(isSecurity).flatMap(({ path: [key] }) => (Object.hasOwn(table, key!) ? table[key!]! : UNLISTED)));
}

/** Settings that are a map from an id to a value: each entry is a setting of its own. Everything else changes whole,
 *  so fields that belong together (an endpoint and its key reference) never come from two sides. */
export const SETTINGS_MAPS: ReadonlySet<string> = new Set(["accounts", "activeAccount", "judgeFailures", "sessionModes", "ttsVoices", "uiPrefs", "workspaceSetupAsked"]);
/** What the engine writes down for itself. No user waits for it, so it may arrive late. */
export const SETTINGS_NOTES: ReadonlySet<string> = new Set(["judgeFailures", "lastModel", "modelsSeen", "oauthMemory"]);

// ── a change ──────────────────────────────────────────────────────────────────────────────────────────

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => !!v && typeof v === "object" && !Array.isArray(v);
const own = (o: unknown, k: string): unknown => (isObj(o) && Object.hasOwn(o, k) ? o[k] : undefined);

/** Equal as JSON: the order of keys does not count, and 0 is -0. */
export function sameJson(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (typeof a !== "object" || typeof b !== "object" || !a || !b || Array.isArray(a) !== Array.isArray(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((k) => Object.hasOwn(b, k) && sameJson((a as Obj)[k], (b as Obj)[k]));
}

/** The changes that turn `before` into `after`. Both are plain JSON objects without secrets. */
export function diffSettings(before: object, after: object): SettingsChange[] {
  const out: SettingsChange[] = [];
  const add = (path: string[], from: unknown, to: unknown, moved = false): void => {
    if (moved || !sameJson(from, to)) out.push({ path, ...(from === undefined ? {} : { from }), ...(to === undefined ? {} : { to }) });
  };
  for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const from = own(before, key), to = own(after, key);
    const entries = SETTINGS_MAPS.has(key) && isObj(to) && (from === undefined || isObj(from)) ? new Set([...Object.keys(from ?? {}), ...Object.keys(to)]) : null;
    // The order of sessionModes is its age: an entry set again to what it was still becomes the youngest.
    const youngest = key === "sessionModes" && isObj(from) && isObj(to) && Object.keys(to).at(-1) !== Object.keys(from).at(-1) ? Object.keys(to).at(-1) : undefined;
    if (entries?.size) for (const id of entries) add([key, id], own(from, id), own(to, id), id === youngest);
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

/** The changes the file does not hold yet, or the first one whose setting has a third value. A change to an entry of a
 *  setting that is there and is no map (a list, a text, null) has a third value: the file is left as it is. */
export function openChanges(file: object, changes: readonly SettingsChange[]): { open: SettingsChange[]; other?: SettingsChange } {
  const noMap = (c: SettingsChange): boolean => c.path.length === 2 && Object.hasOwn(file, c.path[0]!) && !isObj(own(file, c.path[0]!));
  const open = changes.filter((c) => noMap(c) || !sameJson(settingAt(file, c.path), c.to) || (c.path.length === 2 && "from" in c && sameJson(c.from, c.to)));
  return { open, other: open.find((c) => noMap(c) || !sameJson(settingAt(file, c.path), c.from)) };
}

const MAX_MESSAGE = 4 * 1024 * 1024;
/** Half of a surrogate pair, as JSON.stringify writes it (an escaped backslash before it is only text). */
const HALF_PAIR = /(?<!\\)(?:\\\\)*\\ud[89a-f]/;
async function readMessage(req: Request): Promise<ChangeMessage | string> {
  const text = await req.text().catch(() => "");
  if (text.length > MAX_MESSAGE) return "the message is too long";
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return "not JSON"; }
  if (!isObj(raw) || raw.v !== 1) return "unknown message version";
  if (typeof raw.id !== "string" || !raw.id || raw.id.length > 64) return "no message id";
  if (!Number.isSafeInteger(raw.expires)) return "no expiry";
  if (!Array.isArray(raw.changes)) return "no changes";
  const seen = new Set<string>(), whole = new Set<string>(), partly = new Set<string>();
  for (const c of raw.changes as unknown[]) {
    const path = own(c, "path");
    if (!Array.isArray(path) || !path.length || !path.every((k) => typeof k === "string" && k !== "" && k !== "__proto__")) return "a change without a path";
    if (path.length !== 1 && !(path.length === 2 && SETTINGS_MAPS.has(path[0]))) return `not a setting: ${path.join(".").slice(0, 80)}`;
    const name = JSON.stringify(path);
    (path.length === 1 ? whole : partly).add(path[0]);
    if (seen.has(name) || (whole.has(path[0]) && partly.has(path[0]))) return `two changes to ${path.join(".").slice(0, 80)}`;
    seen.add(name);
  }
  if (HALF_PAIR.test(JSON.stringify(raw))) return "a text that is not Unicode";
  return raw as unknown as ChangeMessage;
}

// ── the owner ─────────────────────────────────────────────────────────────────────────────────────────

export interface OwnerDeps {
  token: string;
  /** Compare and write, in one go and without giving up control (settings_store.applySent). It looks at `expires`
   *  directly before the new file takes its place, and writes nothing when that time is over. */
  apply(changes: SettingsChange[], expires: number): ChangeResult;
  /** What has to follow a change that is written; runs before the answer. */
  after(effects: ReadonlySet<SettingsEffect>): void | Promise<void>;
}
const STATUS: Record<ChangeResult["result"], number> = { done: 200, changed: 409, expired: 410, invalid: 400, failed: 500 };
export const EXPIRED: ChangeResult = { result: "expired", error: "the change arrived too late" };

/** The owner's route. Answers a message it has already decided with the same answer. */
export function settingsOwner(deps: OwnerDeps): (req: Request) => Promise<Response> {
  const decided = new Map<string, ChangeResult>();
  const reply = (r: ChangeResult): Response => Response.json({ v: 1, ...r }, { status: STATUS[r.result] });
  return async (req) => {
    if (!tokenValid(req.headers.get(SETTINGS_TOKEN_HEADER), deps.token)) return new Response("forbidden", { status: 403 });
    if (req.method !== "POST") return new Response("method not allowed", { status: 405 });
    const msg = await readMessage(req);
    if (typeof msg === "string") return reply({ result: "invalid", error: msg });
    const known = decided.get(msg.id);
    if (known) return reply(known);
    if (Date.now() > msg.expires) return reply(EXPIRED);
    let r: ChangeResult;
    try { r = deps.apply(msg.changes, msg.expires); } catch (e) { return reply({ result: "failed", error: String((e as Error)?.message ?? e).slice(0, 300) }); }
    if (r.result === "expired") return reply(r); // not a decision: the same message may come again with more time
    decided.set(msg.id, r);
    if (decided.size > 256) decided.delete(decided.keys().next().value!);
    const effects = r.result === "done" ? effectsOf(msg.changes) : new Set<SettingsEffect>();
    if (r.result === "done" && msg.credentials === true) for (const e of UNLISTED) effects.add(e);
    if (effects.size) {
      try { await deps.after(effects); } catch (e) { console.error(`[settings] a change was written, but not everything after it was done: ${String((e as Error)?.message ?? e).slice(0, 200)}`); }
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
  /** The settings in the file now, without secrets. */
  file(): object;
  /** Runs when a change is confirmed, before whoever waits for it goes on. */
  confirmed?(changes: readonly SettingsChange[]): void;
}

export const SETTINGS_ELSEWHERE = "This setting was changed elsewhere in the meantime. Nothing was saved; look at the current value and try again.";
export const SETTINGS_OWNER_DOWN = "The setting was not saved: the part of LUCID that keeps the settings did not answer. The old value is still in place. Try again.";
export const SETTINGS_UNCONFIRMED = "LUCID could not confirm that the setting was saved. Check the current value.";
/** What settingsSaved() throws. Its text is for the user; a general error handler passes it on. */
export class SettingsNotSaved extends Error {}

/** Each try listens this much longer than the change is valid: the owner may have written it at the last moment. */
const LATE_MS = 1000;
const RETRY_MS = 100;
const NOTE_RETRY_MS = 1000;

/** `at` is on the clock that only runs forward. `done` settles with the error, or null when it is on disk. */
interface Item { id: string; at: number; changes: SettingsChange[]; credentials?: true; sent: boolean; done: Promise<string | null>; settle(error: string | null): void }

/** One POST, never through a proxy (node:http uses none). Rejects when there is no answer; `reached` runs when someone
 *  took the connection, because from then on the message may be acted on. */
function post(deps: SenderDeps, msg: ChangeMessage, timeoutMs: number, reached?: () => void): Promise<ChangeResult> {
  const body = Buffer.from(JSON.stringify(msg));
  const u = new URL(deps.url);
  return new Promise((resolve, reject) => {
    const req = request({
      hostname: u.hostname.replace(/^\[|\]$/g, ""), port: u.port, path: u.pathname, method: "POST", agent: false,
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
    if (reached) req.on("socket", (s) => s.once("connect", reached));
    req.on("error", (e) => { clearTimeout(timer); reject(e); });
    req.end(body);
  });
}

/** `mine` was counted from a value that is no longer in the file: the same number of new failures, on top of `now`.
 *  Null when this is not a count, or when the file still holds the old value (then the owner had another reason). */
function recount(mine: SettingsChange, now: unknown): SettingsChange | null {
  const failures = (v: unknown): number => { const n = own(v, "failures"); return typeof n === "number" ? n : 0; };
  if (mine.path[0] !== "judgeFailures" || mine.path.length !== 2 || !isObj(mine.to) || sameJson(now, mine.from)) return null;
  return { path: mine.path, ...(now === undefined ? {} : { from: now }), to: { ...mine.to, failures: failures(now) + failures(mine.to) - failures(mine.from) } };
}

/** The changes one HTTP request made that are still open. `closed` once its reply goes out. */
interface RequestScope { open: Promise<string | null>[]; closed: boolean }

export class SettingsSender {
  readonly #deps: SenderDeps;
  readonly #user: Item[] = [];
  readonly #notes: Item[] = [];
  readonly #busy = { user: false, notes: false };
  readonly #scope = new AsyncLocalStorage<RequestScope>();
  readonly #background = new Set<Promise<string | null>>();
  #lastAnswer = 0;
  /** Goes up whenever shown() changes. */
  version = 0;

  constructor(deps: SenderDeps) { this.#deps = deps; }

  /** Changes made here that count although the owner has not answered, oldest first: only those to ordinary settings. */
  shown(): SettingsChange[] { return [...this.#user, ...this.#notes].flatMap((i) => i.changes).filter((c) => !isSecurity(c)); }

  /** Send what one save changed. Notes go one by one beside it: none may hold up or fail the user's change. Settles
   *  with the error of the user's part. */
  send(changes: readonly SettingsChange[]): Promise<string | null> {
    const user = changes.filter((c) => !SETTINGS_NOTES.has(c.path[0]!));
    const done = user.length ? this.#push(this.#user, user) : Promise.resolve(null);
    if (user.length) this.#track(done);
    for (const c of changes) if (SETTINGS_NOTES.has(c.path[0]!)) this.#note(c);
    return done;
  }

  /** Tell the owner that keys in the vault changed. They are saved already, so this never fails the request; the
   *  request only waits for it a while, so that the next message to an agent uses the new key. */
  credentialsChanged(): void {
    const told = this.#notes.find((i) => i.credentials && !i.sent)?.done ?? this.#push(this.#notes, [], true);
    const scope = this.#live();
    if (!scope) return;
    const { promise, resolve } = Promise.withResolvers<string | null>();
    const timer = setTimeout(() => resolve(null), this.#deps.waitMs);
    void told.then(() => { clearTimeout(timer); resolve(null); });
    scope.open.push(promise);
  }

  /** Run a request handler; the first error of the changes it made, or null once all of them are on disk. With `wait`
   *  it starts once the security settings that are open now are decided, so that it builds on what holds. */
  async request<T>(handler: () => Promise<T>, wait: boolean): Promise<{ value: T; error: string | null }> {
    if (wait) await Promise.all(this.#user.filter((i) => i.changes.some(isSecurity)).map((i) => i.done));
    const scope: RequestScope = { open: [], closed: false };
    return this.#scope.run(scope, async () => {
      try {
        const value = await handler();
        let error: string | null = null;
        while (scope.open.length) { const e = await scope.open.shift()!; error ??= e; }
        return { value, error };
      } finally { scope.closed = true; } // no await since the list was empty: a later change is a background one
    });
  }

  /** Wait for the changes made so far (by this request, or by the background); throws when one was not saved. */
  async saved(): Promise<void> {
    const scope = this.#live();
    const open = scope ? scope.open.splice(0) : [...this.#background];
    const error = (await Promise.all(open)).find((e) => e !== null);
    if (error) throw new SettingsNotSaved(error);
  }

  #live(): RequestScope | undefined { const s = this.#scope.getStore(); return s?.closed ? undefined : s; }

  #track(done: Promise<string | null>): void {
    const scope = this.#live();
    if (scope) { scope.open.push(done); return; }
    this.#background.add(done);
    void done.then((error) => { this.#background.delete(done); if (error) console.error(`[settings] ${error}`); });
  }

  #push(queue: Item[], changes: SettingsChange[], credentials?: true): Promise<string | null> {
    const { promise, resolve } = Promise.withResolvers<string | null>();
    queue.push({ id: randomUUID(), at: performance.now(), changes, ...(credentials ? { credentials } : {}), sent: false, done: promise, settle: resolve });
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
    if (error === null) try { this.#deps.confirmed?.(item.changes); } catch (e) { console.error(`[settings] ${String((e as Error)?.message ?? e).slice(0, 200)}`); }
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
    const until = Math.max(item.at, this.#lastAnswer) + this.#deps.waitMs;
    let failure = SETTINGS_OWNER_DOWN;
    let unanswered = false; // someone may have the message and still act on it
    for (let left; (left = until - performance.now()) > 0;) {
      item.sent = true;
      let r: ChangeResult | null = null;
      try {
        r = await post(this.#deps, { v: 1, id: item.id, expires: Math.floor(Date.now() + left), changes: item.changes }, left + LATE_MS, () => { unanswered = true; });
      } catch { /* no answer: again, same id */ }
      if (r) { this.#lastAnswer = performance.now(); unanswered = false; }
      if (r?.result === "done") return null;
      if (r?.result === "changed") return SETTINGS_ELSEWHERE;
      if (r?.result === "invalid") return `The setting was not saved: ${r.error}.`;
      if (r?.result === "failed") failure = `The setting was not saved: ${r.error}`;
      await pause(RETRY_MS);
    }
    // Written, but the answer was lost: the file is the truth.
    try { if (item.sent && item.changes.every((c) => sameJson(settingAt(this.#deps.file(), c.path), c.to))) return null; } catch { /* unreadable: not known to be saved */ }
    return unanswered ? SETTINGS_UNCONFIRMED : failure;
  }

  async #runNotes(): Promise<void> {
    if (this.#busy.notes) return;
    this.#busy.notes = true;
    for (let item; (item = this.#notes[0]);) {
      item.sent = true;
      let r: ChangeResult | null = null;
      try {
        r = await post(this.#deps, { v: 1, id: item.id, expires: Math.floor(Date.now() + this.#deps.waitMs), changes: item.changes, ...(item.credentials ? { credentials: true } : {}) }, this.#deps.waitMs + LATE_MS);
      } catch { /* the owner is down: later */ }
      if (r?.result === "changed") {
        let again: SettingsChange | null = null;
        try { again = recount(item.changes[0]!, settingAt(this.#deps.file(), item.changes[0]!.path)); } catch { /* unreadable: dropped below */ }
        if (again) { item.changes = [again]; item.id = randomUUID(); this.version++; continue; }
      }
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
