// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/engine_handoff.ts - the engine's start line (ADR-0861): what the program that starts the engine tells it, as one
// line on standard input. That program sets LUCID_ENGINE_HANDOFF=stdin and writes the line right after the start; the
// engine takes it before it does anything else. docs/parity/engine-start-line.md describes the line,
// engine_handoff_cases.json holds examples for every program that writes or reads it. An engine started without the
// announcement does not read standard input. Node-safe: settings_store.ts, which Electron main bundles, imports it.

import { createHmac } from "node:crypto";
import { isAbsolute } from "node:path";

export const HANDOFF_ENV = "LUCID_ENGINE_HANDOFF";
export const HANDOFF_VERSION = 1;
/** From the moment the engine starts to wait. The starter writes the line right after the start, so it is normally there. */
export const HANDOFF_TIMEOUT_MS = 10_000;
export const HANDOFF_MAX_BYTES = 1024 * 1024;

export interface EngineHandoff {
  /** The UI token of this launch. */
  mainToken: string;
  /** The key of the main-only vault routes; without it they stay closed. */
  vaultToken?: string;
  /** Stored credentials the engine's vault does not hold yet, by the variable name the engine uses for each. */
  credentials?: Record<string, string>;
  /** The port a program in front of the engine listens on. The engine gives this one out. */
  publicPort?: number;
  /** The token for settings changes between programs (docs/parity/settings-path.md). */
  settingsToken?: string;
  /** The socket file the engine listens on instead of a port. Only with a publicPort. */
  engineSocket?: string;
  /** What the engine proves itself with to the program in front (engineProof). Only with a publicPort. */
  engineSecret?: string;
  /** The token for the calls the Rust engine makes to this one (internal_routes.ts). Only with an engineSocket. */
  internalToken?: string;
  /** Who owns each group of routes and files in this run (engine_owners.ts). */
  owners?: Record<string, string>;
  /** What the Rust engine's chat left to this one, which has it from now on: what the composer was set to, and whether
   *  there was a conversation (it is in the file of the last session). */
  chat?: { mode: string; session: boolean };
  /** While the program in front owns the group `personal`: the key and address of its door (personal_door.ts). Both or
   *  neither, and only with a publicPort. */
  personalKey?: string;
  personalUrl?: string;
  /** Stop omp after this many milliseconds without use, and start it when it is needed (docs/parity/lean-start.md).
   *  Without it omp runs all the time. */
  ompIdleMs?: number;
  /** The same for whisper-server. */
  whisperIdleMs?: number;
}

export type HandoffRefusal = "announcement" | "none" | "size" | "json" | "version" | "mainToken" | "vaultToken" | "credentials" | "publicPort" | "settingsToken" | "engineSocket" | "engineSecret" | "internalToken" | "chat" | "owners" | "personalKey" | "personalUrl" | "ompIdleMs" | "whisperIdleMs";
const WHY: Record<HandoffRefusal, string> = {
  announcement: `${HANDOFF_ENV} names a way this engine does not know (it knows "stdin")`,
  none: "the program that started it announced a line on standard input and none came",
  size: "the line on standard input is too long",
  json: "the line on standard input is not a JSON object",
  version: `the line on standard input has a version this engine does not know (it knows ${HANDOFF_VERSION})`,
  mainToken: "mainToken is missing from the line on standard input or is not a token",
  vaultToken: "vaultToken in the line on standard input is not a token",
  credentials: "credentials in the line on standard input is not an object",
  publicPort: "publicPort in the line on standard input is not a port",
  settingsToken: "settingsToken in the line on standard input is not a token",
  engineSocket: "engineSocket in the line on standard input is not a full path, or there is no publicPort with it",
  internalToken: "internalToken in the line on standard input is not a token of its own, or there is no engineSocket with it",
  chat: "chat in the line on standard input does not say what the chat was set to",
  owners: "owners in the line on standard input does not name one engine for each group",
  engineSecret: "engineSecret in the line on standard input is not a token, or there is no publicPort with it",
  personalKey: "personalKey in the line on standard input is not a channel key, or there is no personalUrl with it",
  personalUrl: "personalUrl in the line on standard input is not the personal door on the public port, or there is no personalKey with it",
  ompIdleMs: "ompIdleMs in the line on standard input is not a time in milliseconds",
  whisperIdleMs: "whisperIdleMs in the line on standard input is not a time in milliseconds",
};
/** The message never holds any part of the line. */
export class HandoffError extends Error {
  constructor(readonly refusal: HandoffRefusal) {
    super(WHY[refusal]);
    this.name = "HandoffError";
  }
}

const TOKEN_RE = /^[\x21-\x7e]{32,512}$/;
const CREDENTIAL_NAME_RE = /^LUCID_[A-Z0-9_]+$/;
const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const isPort = (v: unknown): v is number => Number.isInteger(v) && (v as number) >= 1 && (v as number) <= 65535;
/** A time a timer can wait. */
const isTime = (v: unknown): v is number => Number.isInteger(v) && (v as number) >= 1 && (v as number) <= 0x7fff_ffff;
const isToken = (v: unknown): v is string => typeof v === "string" && TOKEN_RE.test(v);

/** The line, its newline included. */
export function handoffLine(h: EngineHandoff): string {
  return `${JSON.stringify({ v: HANDOFF_VERSION, ...h })}\n`;
}

/** Read the line. Fields this engine does not know are ignored; so is a credential with an unusable name or value,
 *  because one stored entry must not keep the engine from starting. Everything else that does not fit throws. */
export function parseHandoff(line: string): EngineHandoff {
  let o: unknown;
  try { o = JSON.parse(line); } catch { throw new HandoffError("json"); } // JSON.parse's own message quotes the text
  if (!isObject(o)) throw new HandoffError("json");
  if (o.v !== HANDOFF_VERSION) throw new HandoffError("version");
  if (!isToken(o.mainToken)) throw new HandoffError("mainToken");
  if (o.vaultToken !== undefined && !isToken(o.vaultToken)) throw new HandoffError("vaultToken");
  if (o.credentials !== undefined && !isObject(o.credentials)) throw new HandoffError("credentials");
  if (o.publicPort !== undefined && !isPort(o.publicPort)) throw new HandoffError("publicPort");
  if (o.settingsToken !== undefined && !isToken(o.settingsToken)) throw new HandoffError("settingsToken");
  if (o.engineSocket !== undefined && !(typeof o.engineSocket === "string" && isAbsolute(o.engineSocket) && !o.engineSocket.includes("\0") && o.publicPort)) throw new HandoffError("engineSocket");
  if (o.internalToken !== undefined && !(isToken(o.internalToken) && o.engineSocket && ![o.mainToken, o.vaultToken, o.settingsToken, o.engineSecret].includes(o.internalToken))) throw new HandoffError("internalToken");
  if (o.chat !== undefined && !(isObject(o.chat) && typeof o.chat.mode === "string" && typeof o.chat.session === "boolean")) throw new HandoffError("chat");
  if (o.owners !== undefined && !(isObject(o.owners) && Object.values(o.owners).every((v) => v === "typescript" || v === "rust"))) throw new HandoffError("owners");
  if (o.engineSecret !== undefined && !(isToken(o.engineSecret) && o.publicPort)) throw new HandoffError("engineSecret");
  if (o.personalKey !== undefined && !(typeof o.personalKey === "string" && /^[0-9a-f]{64}$/.test(o.personalKey) && o.personalUrl !== undefined)) throw new HandoffError("personalKey");
  if (o.personalUrl !== undefined && !(o.personalUrl === `http://127.0.0.1:${o.publicPort}/internal/personal` && o.publicPort && o.personalKey !== undefined)) throw new HandoffError("personalUrl");
  if (o.ompIdleMs !== undefined && !isTime(o.ompIdleMs)) throw new HandoffError("ompIdleMs");
  if (o.whisperIdleMs !== undefined && !isTime(o.whisperIdleMs)) throw new HandoffError("whisperIdleMs");
  const credentials: Record<string, string> = {};
  for (const [name, value] of Object.entries(o.credentials ?? {})) {
    if (CREDENTIAL_NAME_RE.test(name) && typeof value === "string" && value && !value.includes("\0")) credentials[name] = value;
  }
  return {
    mainToken: o.mainToken, ...(o.vaultToken === undefined ? {} : { vaultToken: o.vaultToken }), credentials,
    ...(o.publicPort === undefined ? {} : { publicPort: o.publicPort }),
    ...(o.settingsToken === undefined ? {} : { settingsToken: o.settingsToken }),
    ...(o.engineSocket === undefined ? {} : { engineSocket: o.engineSocket as string }),
    ...(o.internalToken === undefined ? {} : { internalToken: o.internalToken as string }),
    ...(o.chat === undefined ? {} : { chat: o.chat as EngineHandoff["chat"] }),
    ...(o.owners === undefined ? {} : { owners: o.owners as Record<string, string> }),
    ...(o.engineSecret === undefined ? {} : { engineSecret: o.engineSecret as string }),
    ...(o.personalKey === undefined ? {} : { personalKey: o.personalKey as string, personalUrl: o.personalUrl as string }),
    ...(o.ompIdleMs === undefined ? {} : { ompIdleMs: o.ompIdleMs }),
    ...(o.whisperIdleMs === undefined ? {} : { whisperIdleMs: o.whisperIdleMs }),
  };
}

/** The header beside a health question in which the program in front asks for the engine's proof. */
export const CHALLENGE_HEADER = "x-lucid-challenge";
/** The engine's answer to a challenge, or null when there is none to answer. Rust: src/proof.rs in the crate lucid-engine. */
export function engineProof(secret: string | undefined, challenge: string | null): string | null {
  return secret && challenge && /^[0-9a-f]{64}$/.test(challenge) ? createHmac("sha256", secret).update(challenge).digest("hex") : null;
}

/** The first line of `input`, without its newline. What follows it is not read as anything. */
export function readFirstLine(input: NodeJS.ReadableStream, timeoutMs = HANDOFF_TIMEOUT_MS): Promise<string> {
  const { promise, resolve, reject } = Promise.withResolvers<string>();
  const chunks: Buffer[] = [];
  let size = 0;
  const onData = (c: Buffer | string): void => {
    const b = typeof c === "string" ? Buffer.from(c) : c;
    const end = b.indexOf(10);
    chunks.push(end < 0 ? b : b.subarray(0, end));
    size += chunks.at(-1)!.length;
    if (size > HANDOFF_MAX_BYTES) reject(new HandoffError("size"));
    else if (end >= 0) resolve(Buffer.concat(chunks).toString("utf8"));
  };
  const onEnd = (): void => reject(new HandoffError("none"));
  const timer = setTimeout(onEnd, timeoutMs);
  input.on("data", onData).on("end", onEnd).on("error", onEnd);
  return promise.finally(() => {
    clearTimeout(timer);
    input.off("data", onData).off("end", onEnd); // "error" stays handled
    input.pause();
  });
}

/** The engine's side: the hand-over its starter announced, or null for an engine started by hand. */
export async function takeHandoff(env: Record<string, string | undefined> = process.env, input: NodeJS.ReadableStream = process.stdin, timeoutMs = HANDOFF_TIMEOUT_MS): Promise<EngineHandoff | null> {
  const way = env[HANDOFF_ENV];
  delete env[HANDOFF_ENV]; // an engine started from inside this one gets no line from whoever started this one
  if (!way) return null;
  if (way !== "stdin") throw new HandoffError("announcement");
  return parseHandoff(await readFirstLine(input, timeoutMs));
}
