// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/manager.ts - P-COLLAB.3 (ADR-0192): the backend host lifecycle owner.
//
// One `CollabManager` per LUCID backend owns the CURRENT share: it mints the room + invite links, stands up
// a `CollabHost` over a relay transport, taps the live session's ChatEvents into it, and exposes a small
// status the Share panel renders. It is transport- and policy-injectable (`CollabManagerDeps`) so the whole
// lifecycle is unit-testable headless - the real deps (in dev.ts) build a `CollabSocket` and resolve the
// authorized relay from settings; a test passes a mock transport + a fake relay.
//
// Fail-closed (invariant #3): `start` REFUSES when no relay is authorized (no self-hosted URL and the public
// relay not opted in) - sharing never silently falls back to a default egress target. Phase 1 is view-only:
// the room still mints a write token (so P-COLLAB.3 guest-write can light up later) but the host is created
// with guest-write OFF, so every guest - even one holding the full link - is read-only.

import { CollabHost, type HostTransport } from "./host.ts";
import { generateRoomId, mintRoomLinks } from "./link.ts"; // P-COLLAB.19 (ADR-0241): one room, two capabilities
import { generateRoomKey, generateWriteToken, importRoomKey } from "./crypto.ts";
import type { ChatEvent } from "../renderer/chat_events.ts";
import type { CollabOptions, CollabParticipant, CollabTranscriptTurn, PromptAudio, SttSource } from "./frames.ts";
import { authorizeRelayBind, authorizeRelayConnect, managedPolicyNow, type ManagedConfig, type RelayAuthz } from "../managed_config.ts";

/** An authorized relay endpoint: `wsBase` is the origin (no path); `httpBase` its http(s) form for links.
 *  `pwaBase` (P-REMOTE.2b): when set (the hosted rendezvous), the browser invite points at the phone PWA
 *  (`<pwaBase>/#<roomId>.<secret>`) instead of the relay host, so scanning it on a phone opens the PWA. */
export interface RelayTarget { wsBase: string; httpBase: string; label: string; source: string; pwaBase?: string; gated?: boolean }

/** P-COLLAB.22: the hosting check for `wsBase`, where `serving` is the address of the relay this device serves
 *  right now (null when none). Only that relay counts as this device's own; the same address after it stopped
 *  serving is an external relay like any other. */
export function hostingAuthz(wsBase: string, serving: string | null, mc: ManagedConfig | null, damaged: string | null = null): RelayAuthz {
  return hostingRelayAuthz(asServedNow({ wsBase, httpBase: "", label: "", source: "external" }, serving), mc, damaged);
}

/** `relay` labelled "embedded" exactly when it is the relay this device serves now (`serving`), else "external". */
export function asServedNow(relay: RelayTarget, serving: string | null): RelayTarget {
  return { ...relay, source: serving && sameOrigin(relay.wsBase, serving) ? "embedded" : relay.source === "embedded" ? "external" : relay.source };
}

function sameOrigin(a: string, b: string): boolean {
  try { return new URL(a).origin === new URL(b).origin; } catch { return false; }
}

/** The first-party hosted relay, by its parsed host name, over wss only (it receives the sign-in token). */
export function isHostedRelay(wsBase: string): boolean {
  try { const u = new URL(wsBase); return u.protocol === "wss:" && u.hostname.toLowerCase() === "relay.aiworkshopapps.com"; } catch { return false; }
}

/** The sign-in token may travel to `wsBase`: over wss, or over plain ws only to this machine. */
export function tokenTransportOk(wsBase: string): boolean {
  try {
    const u = new URL(wsBase);
    const h = u.hostname.replace(/^\[|\]$/g, "").toLowerCase();
    return u.protocol === "wss:" || (u.protocol === "ws:" && (h === "127.0.0.1" || h === "::1" || h === "localhost"));
  } catch { return false; }
}

/** A relay address the socket can dial: ws or wss with a host. */
export function isRelayWsUrl(url: string): boolean {
  try { const u = new URL(url); return (u.protocol === "ws:" || u.protocol === "wss:") && !!u.hostname && isRelayOrigin(url); } catch { return false; }
}

/** No user name, password, query or fragment in a relay address. */
function isRelayOrigin(url: string): boolean {
  try { const u = new URL(url); return !u.username && !u.password && !u.search && !u.hash && !/[?#]/.test(url); } catch { return false; }
}

/** P-COLLAB.22: the collab setting of `mc` that has the wrong type, as a reason naming it, or null. */
function collabSettingProblem(mc: ManagedConfig | null): string | null {
  const c: unknown = (mc as { collab?: unknown } | null)?.collab;
  if (c === undefined || c === null) return null;
  const org = mc?.orgName ?? "your organization";
  if (typeof c !== "object" || Array.isArray(c)) return `the collab setting of ${org}'s policy is not a set of collaboration settings, so sharing is turned off`;
  const s = c as Record<string, unknown>;
  const strings = (v: unknown) => v === undefined || (Array.isArray(v) && v.every((x) => typeof x === "string"));
  if (!strings(s.allowedRelays)) return `the allowedRelays setting of ${org}'s policy is not a list of relay addresses, so sharing is turned off`;
  if (!strings(s.allowedBinds)) return `the allowedBinds setting of ${org}'s policy is not a list of addresses, so sharing is turned off`;
  if (s.allowServe !== undefined && typeof s.allowServe !== "boolean") return `the allowServe setting of ${org}'s policy is not true or false, so sharing is turned off`;
  return null;
}

/** P-COLLAB.22 (ADR-0847): may a share be hosted through `relay` under managed policy `mc`? A relay must pass
 *  the join path's allowedRelays check (same reason text). This device's own embedded relay is governed by
 *  allowServe + allowedBinds instead: loopback is allowed, any other bind only when allowedBinds lists it. */
export function hostingRelayAuthz(relay: RelayTarget, mc: ManagedConfig | null, damaged: string | null = null): RelayAuthz {
  if (damaged) return { ok: false, reason: "the organization's policy is present but cannot be read, so sharing is turned off" };
  if (Array.isArray(mc) || (mc !== null && typeof mc !== "object")) return { ok: false, reason: "the organization's policy is not a set of settings, so sharing is turned off" };
  if (!isRelayOrigin(relay.wsBase)) return { ok: false, reason: "a relay address is a scheme, a host and a port, without a user name, password, query or fragment" };
  const shape = collabSettingProblem(mc);
  if (shape) return { ok: false, reason: shape };
  if (relay.source !== "embedded") return authorizeRelayConnect(relay.wsBase, mc);
  let u: URL;
  try { u = new URL(relay.wsBase); } catch { return { ok: false, reason: "malformed relay endpoint" }; }
  const port = u.port ? Number(u.port) : (u.protocol === "wss:" ? 443 : 80);
  return authorizeRelayBind(u.hostname.replace(/^\[|\]$/g, ""), port, mc);
}

/** The hosting check for `relay` against the administrator's policy sources as they are at this call (the
 *  policy file is read again each time), with `serving` as in `hostingAuthz`. */
export function hostingRelayAuthzNow(relay: RelayTarget, serving: string | null): RelayAuthz {
  const now = managedPolicyNow();
  return hostingRelayAuthz(asServedNow(relay, serving), now.config, now.damaged);
}

/** A managed-policy refusal from `start`; its message is the policy reason, safe to show the user. */
export class RelayRefusedError extends Error {}

export interface CollabManagerDeps {
  /** Resolve + authorize the relay, or null to REFUSE the share (fail-closed). */
  resolveRelay(): RelayTarget | null;
  /** P-COLLAB.22: managed relay policy for hosting, run on the resolved relay before any room, key or link
   *  is made, and again whenever a running share's transport reconnects. Real = `hostingRelayAuthz`. */
  authorizeRelay(relay: RelayTarget): RelayAuthz;
  /** P-COLLAB.22: the relay check ended a running share; `share` is its status just before it ended. */
  onRelayEnded?: (reason: string, share: ShareStatus) => void;
  /** Session metadata for the welcome header (never credentials or file paths). */
  sessionInfo(): { sessionId: string; title: string; model: string; hostName: string };
  /** Build the host's relay transport for a room. Real = a `CollabSocket`; test = a mock. */
  makeTransport(opts: { wsUrl: string; key: CryptoKey; relay: RelayTarget; authorizeDial: () => string | null }): HostTransport;
  /** Injected clock (the workflow/test host forbids Date.now()); UNIX ms. */
  now(): number;
  /** P-COLLAB.12: run an EDIT guest's prompt in the host's session (through the host's fail-closed gate).
   *  P-REMOTE.8: `images` (validated data URLs) ride along as vision input, staged into the host composer.
   *  P-REMOTE.14: `sttSource` is the validated transcription provenance, staged with the turn for the audit. */
  onGuestPrompt?: (text: string, guest: CollabParticipant, images?: string[], audio?: PromptAudio, sttSource?: SttSource) => void;
  /** P-COLLAB.12: an EDIT guest asked to stop the in-flight turn. */
  onGuestAbort?: (guest: CollabParticipant) => void;
  /** P-COLLAB.18 (ADR-0204): a guest joined/left the hosted share (host-authoritative audit hook). */
  onParticipant?: (kind: "join" | "leave", guest: CollabParticipant) => void;
  /** P-COLLAB.14: the pickable model + already-used-folder allowlists to offer EDIT guests, or null for none.
   *  Re-read on every share start + `refreshOptions()` (so a local or guest switch re-broadcasts the update). */
  collabOptions?: () => CollabOptions | null;
  /** P-COLLAB.14: an EDIT guest picked a model (already re-validated host-side against `collabOptions`). */
  onGuestSetModel?: (value: string, guest: CollabParticipant) => void;
  /** P-COLLAB.14: an EDIT guest picked an already-used folder by its OPAQUE id (validated host-side). */
  onGuestSetWorkspace?: (id: string, guest: CollabParticipant) => void;
  /** P-PWA-FLEET.1: an EDIT guest prompts / stops / answers a fleet lane, or injects a mid-turn operator
   *  note ("master" or a laneId). All edit-gated host-side; laneId/target validated by the backend wiring. */
  onGuestFleetPrompt?: (laneId: string, text: string, guest: CollabParticipant) => void;
  onGuestFleetStop?: (laneId: string, guest: CollabParticipant) => void;
  onGuestFleetAnswer?: (laneId: string, allow: boolean, scope: "once" | "session" | undefined, guest: CollabParticipant) => void;
  onGuestInterject?: (target: string, text: string, guest: CollabParticipant) => void;
  /** P-REMOTE.14: the host's CUI + lockdown stance, re-read per welcome/state push and per incoming prompt.
   *  Guests use it to decide whether device speech-to-text is allowed; absent = strictest (fail-closed). */
  posture?: () => { cui: boolean; lockdown: boolean };
  /** P-PWA-FOCUS.1: a fleet lane's recent turns, for the `lane-sync` replay sent when a guest starts
   *  watching that lane. Wired to the lane engine's own bounded recovery transcript, so watching a lane
   *  retains nothing extra. Expected to return a COPY. */
  laneTranscript?: (laneId: string) => CollabTranscriptTurn[];
}

export interface ShareStatus {
  active: boolean;
  roomId?: string;
  /** The full (edit-capable) link, held back in Phase 1 UI but returned for when guest-write lights up. */
  fullLink?: string;
  /** The view (read-only) link: the default thing to share in Phase 1. */
  viewLink?: string;
  /** The browser deep link a phone opens: EDIT-capable when the share allows editing, else view-only. */
  browserLink?: string;
  /** P-COLLAB.19: the always-VIEW-ONLY browser/phone link - hand it to watch-only guests on an edit share. */
  browserViewLink?: string;
  relayLabel?: string;
  relaySource?: string;
  startedAt?: number;
  /** P-COLLAB.12: true when this share was started with EDIT allowed (a full-link guest can drive the host). */
  allowEdit?: boolean;
  participantCount: number;
  participants: CollabParticipant[];
}

const IDLE: ShareStatus = { active: false, participantCount: 0, participants: [] };

export class CollabManager {
  readonly #deps: CollabManagerDeps;
  #host: CollabHost | null = null;
  #allowEdit = false;
  /** Bumped by every start and stop: a start that finds it changed after its await gives up. */
  #gen = 0;
  #room: { roomId: string; fullLink: string; viewLink: string; browserLink: string; browserViewLink: string; label: string; source: string; startedAt: number } | null = null;

  constructor(deps: CollabManagerDeps) {
    this.#deps = deps;
  }

  get active(): boolean {
    return this.#host !== null;
  }

  /** Begin sharing. Throws (fail-closed) if no relay is authorized. Restarts cleanly if already active.
   *  `allowEdit` grants a FULL-link guest the ability to drive the host (P-COLLAB.12); default view-only. */
  async start(opts: { allowEdit?: boolean } = {}): Promise<ShareStatus> {
    const relay = this.#deps.resolveRelay();
    if (!relay) {
      throw new Error("no collaboration relay is configured - set a self-hosted relay URL in Settings, or opt into the public relay");
    }
    const authz = this.#deps.authorizeRelay(relay);
    if (!authz.ok) throw new RelayRefusedError(authz.reason ?? "this relay is not approved");
    if (this.#host) this.stop("restarting the share");
    const gen = ++this.#gen;
    const allowEdit = !!opts.allowEdit;

    const roomId = generateRoomId();
    const rawKey = generateRoomKey();
    const token = generateWriteToken();
    const key = await importRoomKey(rawKey);
    if (gen !== this.#gen) throw new Error("the share was stopped or replaced while it was starting");
    // This device's own relay may stop serving during the await; ask again before dialing it.
    const again = relay.source === "embedded" ? this.#deps.authorizeRelay(relay) : authz;
    if (!again.ok) throw new RelayRefusedError(again.reason ?? "this relay is not approved");

    const wsUrl = `${relay.wsBase.replace(/\/+$/, "")}/r/${roomId}`;
    const transport = this.#deps.makeTransport({ wsUrl, key, relay, authorizeDial: () => { const a = this.#deps.authorizeRelay(relay); return a.ok ? null : (a.reason ?? "this relay is not approved"); } });
    // P-COLLAB.22: every reconnect (drop + resume, or a planned rotation that only re-opens) re-checks policy;
    // the first open is the one start() just checked. Refused -> the share ends.
    let opened = false;
    const recheck = (): void => {
      if (this.#host !== host) return;
      const a = this.#deps.authorizeRelay(relay);
      if (a.ok) return;
      const share = this.status();
      this.stop("the relay is no longer approved");
      this.#deps.onRelayEnded?.(a.reason ?? "this relay is not approved", share);
    };
    transport.onOpen = () => { if (opened) recheck(); opened = true; };
    // After a close the next open is a reconnect, also when the first dial never opened. A terminal close (the
    // socket refused a dial) is checked too, so the share ends with the reason.
    transport.onClose = (_reason, willReconnect) => { if (willReconnect) opened = true; recheck(); };

    const info = this.#deps.sessionInfo();
    const startedAt = this.#deps.now();
    const host = new CollabHost(transport, {
      header: { sessionId: info.sessionId, title: info.title, model: info.model, hostName: info.hostName, startedAt },
      writeToken: token,        // proven by a full-link guest to unlock EDIT
      allowGuestWrite: allowEdit, // P-COLLAB.12: only when the host shares an EDIT link
      // A guest prompt/abort reaches the host's session ONLY through these - and there, the host's fail-closed
      // scan gate + exec/egress approvals still apply to every tool call (the guest bypasses nothing).
      onGuestPrompt: this.#deps.onGuestPrompt,
      onGuestAbort: this.#deps.onGuestAbort,
      onParticipant: this.#deps.onParticipant,
      // P-COLLAB.14: offer EDIT guests the model + already-used-folder allowlists, and honor their picks.
      options: this.#deps.collabOptions?.() ?? null,
      onGuestSetModel: this.#deps.onGuestSetModel,
      onGuestSetWorkspace: this.#deps.onGuestSetWorkspace,
      // P-PWA-FLEET.1: fleet controls + mid-turn interjection (edit-gated in CollabHost like set-model).
      onGuestFleetPrompt: this.#deps.onGuestFleetPrompt,
      onGuestFleetStop: this.#deps.onGuestFleetStop,
      onGuestFleetAnswer: this.#deps.onGuestFleetAnswer,
      onGuestInterject: this.#deps.onGuestInterject,
      // P-REMOTE.14: the CUI + lockdown stance guests decide device speech-to-text from, and the host's
      // fail-closed backstop against cloud-transcribed text entering a CUI session.
      posture: this.#deps.posture,
      // P-PWA-FOCUS.1: the replay a guest gets when it starts watching a lane. Absent provider = no replay,
      // and the live stream still arrives.
      laneTranscript: this.#deps.laneTranscript,
    });
    this.#host = host;
    try { host.start(); } catch (e) { this.#host = null; try { transport.close(); } catch { /* never opened */ } throw e; }
    if (this.#host !== host) throw new RelayRefusedError(this.#deps.authorizeRelay(relay).reason ?? "this relay is not approved"); // its first dial was refused
    this.#allowEdit = allowEdit;

    // P-COLLAB.10: the shared links CARRY the relay endpoint (`<wss://relay>/r/roomId.secret`), so a guest who
    // pastes one knows WHERE to connect without any extra config.
    // P-REMOTE.2b + P-COLLAB.19 (ADR-0241): mint EVERY link form for the one room - the full link drives, the
    // view link watches, and each has a phone/browser twin - so a host hands DIFFERENT links to different
    // guests. The write token discriminates per guest; allowEdit still gates writes host-side (fail-closed).
    const links = mintRoomLinks({ wsBase: relay.wsBase, httpBase: relay.httpBase, ...(relay.pwaBase ? { pwaBase: relay.pwaBase } : {}) }, roomId, rawKey, token, allowEdit);
    this.#room = { roomId, ...links, label: relay.label, source: relay.source, startedAt };
    return this.status();
  }

  /** P-COLLAB.22: the relay a direct peer-to-peer host may signal through, checked as a hosted share is.
   *  `relay` is present only when approved. */
  authorizedRelay(): RelayAuthz & { relay?: RelayTarget } {
    const relay = this.#deps.resolveRelay();
    if (!relay) return { ok: false };
    const authz = this.#deps.authorizeRelay(relay);
    return authz.ok ? { ok: true, relay } : authz;
  }

  /** End the current share (idempotent). */
  stop(reason = "host ended the session"): ShareStatus {
    this.#gen++;
    const host = this.#host;
    this.#host = null; // first, so the transport's close during host.stop is not taken for a reconnect
    host?.stop(reason);
    this.#room = null;
    this.#allowEdit = false;
    return IDLE;
  }

  /** Forward one live session event to the share, if active.
   *  P-PWA-FOCUS.1: `lane` scopes the event to a FLEET LANE's conversation, which reaches only the guests
   *  that asked to watch that lane. Omitted = the master session, unchanged. */
  tapEvent(event: ChatEvent, lane?: string): void {
    this.#host?.pushEvent(event, lane);
  }

  /** P-PWA-FOCUS.1: is any guest watching this lane? The lane observer checks before translating events, so
   *  a fleet running with no phone attached does no per-event work at all. False when not sharing. */
  laneWatched(laneId: string): boolean {
    return this.#host?.laneWatched(laneId) ?? false;
  }

  /** Record a user prompt into the replay transcript + broadcast it LIVE to guests (P-COLLAB.15), if active.
   *  `from` = the author's display name (a guest's name for a guest-driven turn; omitted -> the host). */
  tapUserTurn(text: string, from?: string): void {
    this.#host?.pushUserTurn(text, from);
  }

  /** P-COLLAB.14: re-read the model + already-used-folder allowlists and push them to the host, which
   *  rebroadcasts `state` + fresh `options` to edit guests. Call after ANY model/workspace switch (local or
   *  guest-driven) so every edit guest's pickers reflect the live selection. No-op when not sharing. */
  refreshOptions(): void {
    this.#host?.setOptions(this.#deps.collabOptions?.() ?? null);
  }

  status(): ShareStatus {
    if (!this.#host || !this.#room) return IDLE;
    return {
      active: true,
      roomId: this.#room.roomId,
      fullLink: this.#room.fullLink,
      viewLink: this.#room.viewLink,
      browserLink: this.#room.browserLink,
      browserViewLink: this.#room.browserViewLink,
      relayLabel: this.#room.label,
      relaySource: this.#room.source,
      startedAt: this.#room.startedAt,
      allowEdit: this.#allowEdit,
      participantCount: this.#host.participantCount,
      participants: this.#host.participants(),
    };
  }
}
