// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/host.ts - P-COLLAB.2 (ADR-0192): the view-only broadcast HOST.
//
// The host owns the room and mirrors the LIVE session out to every joined guest. It is transport-agnostic:
// it drives a `HostTransport` (the real `CollabSocket`, or a mock in tests), so the whole host protocol is
// unit-testable headless. Responsibilities:
//   - Answer a guest `hello` with a `welcome` (session header + recent transcript + current roster + the
//     guest's read-only flag), unicast to that peer.
//   - Broadcast every LUCID `ChatEvent` as an `event` frame so guests render the turn natively.
//   - Keep a rolling roster + transcript, and push a `state` frame on every join/leave. P-REMOTE.16
//     (ADR-0431): the transcript is a seq-numbered RICH journal (turn_journal.ts); a reconnecting guest's
//     `hello.since` gets only the turns it missed, and every live event/user-turn frame carries its seq.
//   - On stop, broadcast `bye` and close the transport.
//
// Security posture (invariant #3, fail-closed): Phase 1 is VIEW-ONLY. Even a guest that presents a valid write
// token is registered read-only and its (future) prompt/abort frames are refused - guest WRITE, which runs
// tools on the HOST's machine, only lands in P-COLLAB.3 behind the host's scan gate. A protocol-version
// mismatch is refused with an `error` frame, never guessed. We never broadcast credentials or file paths -
// only the session model's own `ChatEvent`s and a metadata header.

import type { ChatEvent } from "../renderer/chat_events.ts";
import type {
  CollabOptions,
  CollabParticipant,
  CollabSessionHeader,
  CollabTranscriptTurn,
  GuestFrame,
  HelloFrame,
  LucidCollabFrame,
  PushFrame,
  PushInfoFrame,
} from "./frames.ts";
import { COLLAB_PROTOCOL_VERSION, isGuestFrame, validPromptAudio, validSttSource } from "./frames.ts";
import type { PromptAudio, SttSource } from "./frames.ts";
import { TurnJournal, boundTranscript, clip } from "./turn_journal.ts"; // P-REMOTE.16 (ADR-0431): seq-numbered rich replay
import type { RelayControlMessage } from "@oh-my-pi/pi-wire";

/** The slice of {@link CollabSocket} the host needs - so a mock transport can stand in for tests. */
export interface HostTransport {
  onOpen?: () => void;
  onFrame?: (frame: LucidCollabFrame, fromPeer: number) => void;
  onControl?: (msg: RelayControlMessage) => void;
  onClose?: (reason: string, willReconnect: boolean) => void;
  connect(): void;
  send(frame: LucidCollabFrame, targetPeer?: number): void;
  close(): void;
}

export interface HostStartOpts {
  header: CollabSessionHeader;
  /** The full-link write token bytes (base64url-compared against a guest's `hello.writeToken`), or null for a
   *  view-only room. Held so P-COLLAB.3 can authorize guest writes; in Phase 1 it only sets a guest's
   *  potential access, never grants an actual write. */
  writeToken?: Uint8Array | null;
  /** Default false: no guest may drive the host, regardless of link. Set true (with a full-link write token)
   *  to grant EDIT. Even then, a guest prompt runs on the host through the fail-closed scan gate + approvals. */
  allowGuestWrite?: boolean;
  /** Cap on replayed transcript turns in `welcome` (keeps a big session's welcome bounded). */
  transcriptLimit?: number;
  /** P-COLLAB.12: an EDIT guest sent a prompt to run in the host's session. The host wires this to its own
   *  prompt path, so the turn passes the SAME scan gate + exec/egress approvals as a local prompt.
   *  P-REMOTE.8: `images` (validated data URLs) ride along as vision input, staged into the host composer.
   *  P-REMOTE.14: `sttSource` is the re-validated transcription provenance (undefined = no claim), recorded
   *  with the staged turn so the transcript + audit show where the words were turned into text. */
  onGuestPrompt?: (text: string, guest: CollabParticipant, images?: string[], audio?: PromptAudio, sttSource?: SttSource) => void;
  /** P-COLLAB.12: an EDIT guest asked to stop the in-flight turn. */
  onGuestAbort?: (guest: CollabParticipant) => void;
  /** P-COLLAB.14: the pickable model + already-used-folder allowlists offered to EDIT guests (unicast on
   *  join, rebroadcast on `setOptions`). null = none offered (no pickers appear). */
  options?: CollabOptions | null;
  /** P-COLLAB.14: an EDIT guest picked a model from `options.models`. The host has already re-validated the
   *  value is in the allowlist; wire this to the host's own model-switch path (its UI + omp reconcile). */
  onGuestSetModel?: (value: string, guest: CollabParticipant) => void;
  /** P-COLLAB.14: an EDIT guest picked an already-used folder by its OPAQUE id (validated against
   *  `options.workspaces`). Wire this to the host's own workspace-switch path (resolves id->path locally +
   *  restarts the agent in the new cwd). */
  onGuestSetWorkspace?: (id: string, guest: CollabParticipant) => void;
  /** P-PWA-FLEET.1: an EDIT guest prompts a fleet lane. Wire to the lane manager's prompt path (which
   *  gates + queues); the laneId is validated THERE (unknown lane -> refused), never trusted here. */
  onGuestFleetPrompt?: (laneId: string, text: string, guest: CollabParticipant) => void;
  /** P-PWA-FLEET.1: an EDIT guest stops a fleet lane. */
  onGuestFleetStop?: (laneId: string, guest: CollabParticipant) => void;
  /** P-PWA-FLEET.1: an EDIT guest answers a lane's pending approval. `scope` already re-validated here
   *  (only "once" / "session" / undefined ever reaches the callback - fail-closed on junk). */
  onGuestFleetAnswer?: (laneId: string, allow: boolean, scope: "once" | "session" | undefined, guest: CollabParticipant) => void;
  /** P-PWA-FLEET.1: an EDIT guest injects a mid-turn operator note ("master" or a laneId). The wiring
   *  delivers it OUTSIDE untrusted-content delimiters, marked operator-origin (AGENTS.md #5). */
  onGuestInterject?: (target: string, text: string, guest: CollabParticipant) => void;
  /** P-COLLAB.18 (ADR-0204): a guest joined ("join", on its `hello`) or left ("leave", on relay peer-left).
   *  Host-authoritative audit hook: the caller records a metadata-only telemetry event. */
  onParticipant?: (kind: "join" | "leave", guest: CollabParticipant) => void;
  /** P-REMOTE.14: the host's CUI + lockdown stance, read FRESH on every welcome/state push and on every
   *  incoming prompt (so flipping a session's mode lands immediately). Guests use it to decide whether
   *  device speech-to-text is allowed at all. Absent = the strictest posture (fail-closed). */
  posture?: () => { cui: boolean; lockdown: boolean };
  /** P-PWA-FOCUS.1: a lane's recent turns, for the `lane-sync` replay a guest gets when it starts watching
   *  that lane. Absent = no replay (the live stream still arrives), so an older wiring degrades to "you see
   *  it from here on" rather than failing. The provider is expected to hand back a COPY. */
  laneTranscript?: (laneId: string) => CollabTranscriptTurn[];
  /** P-PWAPUSH.1 (ADR-0793): where an EDIT guest's phone push subscription goes (phone_push.ts). Absent = this
   *  host sends no phone notifications, and every `push` frame is answered with available false. */
  push?: CollabPushSink;
}

/** P-PWAPUSH.1 (ADR-0793): the engine's phone push registry, as the host sees it. The guest is the registered
 *  participant (its cleaned name keys the paired phone); the host has already checked it holds EDIT access. */
export interface CollabPushSink {
  /** The VAPID public key (base64url), or null when the engine cannot hold one (no OS vault): fail-closed. */
  vapidKey(): Promise<string | null>;
  /** ADR-0804: why policy keeps phone push off (regulated posture, FIPS, CUI lockdown), or null. Asked first. */
  blocked?(): string | null;
  /** False while the desktop's Phone push switch or its master notification switch is off. */
  enabled(): boolean;
  /** Keep a subscription for this guest. Re-validates everything (allowed push service, key shapes). */
  subscribe(guest: CollabParticipant, subscription: unknown, device: unknown): Promise<{ ok: boolean; message?: string }>;
  unsubscribe(guest: CollabParticipant, endpoint: string): void;
  has(guest: CollabParticipant, endpoint: string): boolean;
}

const DEFAULT_TRANSCRIPT_LIMIT = 40;
/** A push service URL longer than this is refused before it reaches the sink. */
const MAX_PUSH_ENDPOINT = 2048;
const MAX_NAME_LEN = 48;

/** A live view-only share. Construct with a wired transport, `start()`, then feed it the session's events. */
export class CollabHost {
  readonly #transport: HostTransport;
  #header: CollabSessionHeader;
  #writeTokenB64: string | null;
  #allowGuestWrite: boolean;
  #transcriptLimit: number;
  #onGuestPrompt?: (text: string, guest: CollabParticipant, images?: string[], audio?: PromptAudio, sttSource?: SttSource) => void;
  #onGuestAbort?: (guest: CollabParticipant) => void;
  #onParticipant?: (kind: "join" | "leave", guest: CollabParticipant) => void;
  #onGuestSetModel?: (value: string, guest: CollabParticipant) => void;
  #onGuestSetWorkspace?: (id: string, guest: CollabParticipant) => void;
  #onGuestFleetPrompt?: (laneId: string, text: string, guest: CollabParticipant) => void;
  #onGuestFleetStop?: (laneId: string, guest: CollabParticipant) => void;
  #onGuestFleetAnswer?: (laneId: string, allow: boolean, scope: "once" | "session" | undefined, guest: CollabParticipant) => void;
  #onGuestInterject?: (target: string, text: string, guest: CollabParticipant) => void;
  #options: CollabOptions | null;
  #posture?: () => { cui: boolean; lockdown: boolean };
  #laneTranscript?: (laneId: string) => CollabTranscriptTurn[];
  #push?: CollabPushSink;

  #participants = new Map<number, CollabParticipant>();
  /** P-REMOTE.16: the master session's seq-numbered rich turns. Retains twice the fresh-join window so a
   *  reconnecting guest that was away a while can still be backfilled exactly. */
  readonly #journal: TurnJournal;
  #model: string;
  #contextPct: number | null = null;
  #stopped = false;

  constructor(transport: HostTransport, opts: HostStartOpts) {
    this.#transport = transport;
    this.#header = opts.header;
    this.#model = opts.header.model;
    this.#writeTokenB64 = opts.writeToken ? b64url(opts.writeToken) : null;
    this.#allowGuestWrite = opts.allowGuestWrite ?? false;
    this.#transcriptLimit = opts.transcriptLimit ?? DEFAULT_TRANSCRIPT_LIMIT;
    this.#journal = new TurnJournal({ maxTurns: this.#transcriptLimit * 2 });
    this.#onGuestPrompt = opts.onGuestPrompt;
    this.#onGuestAbort = opts.onGuestAbort;
    this.#onParticipant = opts.onParticipant;
    this.#onGuestSetModel = opts.onGuestSetModel;
    this.#onGuestSetWorkspace = opts.onGuestSetWorkspace;
    this.#onGuestFleetPrompt = opts.onGuestFleetPrompt;
    this.#onGuestFleetStop = opts.onGuestFleetStop;
    this.#onGuestFleetAnswer = opts.onGuestFleetAnswer;
    this.#onGuestInterject = opts.onGuestInterject;
    this.#options = opts.options ?? null;
    this.#posture = opts.posture;
    this.#laneTranscript = opts.laneTranscript;
    this.#push = opts.push;
  }

  /** Wire the transport callbacks and open the relay connection. */
  start(): void {
    this.#transport.onFrame = (frame, fromPeer) => this.#onFrame(frame, fromPeer);
    this.#transport.onControl = (msg) => this.#onControl(msg);
    this.#transport.connect();
  }

  /** Current roster snapshot (host is implicit; these are the joined guests). */
  participants(): CollabParticipant[] {
    return [...this.#participants.values()];
  }

  get participantCount(): number {
    return this.#participants.size;
  }

  /** Record a user prompt into the replay transcript AND broadcast it LIVE (P-COLLAB.15) so every joined guest
   *  sees who typed what, in order. `from` is the author's display name (default: the host's own name). */
  pushUserTurn(text: string, from?: string): void {
    // P-REMOTE.16: the journal settles any in-flight answer first and mints the turn's seq; the live frame
    // carries that seq so a guest can tag what it folded and later replace exactly the turns a welcome re-sends.
    const seq = this.#journal.user(text, from);
    if (this.#stopped) return;
    this.#broadcast({ t: "user-turn", text: clip(text), from: (from || this.#header.hostName || "host"), seq });
  }

  /** P-COLLAB.14: refresh the pickable model + already-used-folder allowlists (call when the host switches
   *  either, by a guest or locally). Updates the reported model + header, then rebroadcasts `state` to everyone
   *  and unicasts the fresh `options` to each EDIT guest (a view guest never receives folder/model lists).
   *  No-op once stopped. */
  setOptions(options: CollabOptions | null): void {
    if (this.#stopped) return;
    this.#options = options;
    if (options?.activeModel) {
      this.#model = options.activeModel;
      this.#header = { ...this.#header, model: options.activeModel };
    }
    this.#broadcastState();
    if (!options) return;
    for (const g of this.#participants.values()) {
      if (g.access === "edit") this.#transport.send({ t: "options", options }, g.peerId);
    }
  }

  /**
   * Feed one LUCID session event to the share: broadcast it to guests, and fold `done`/`usage` into the
   * host's transcript + status so a later joiner's `welcome` reflects the current state.
   */
  pushEvent(event: ChatEvent, lane?: string): void {
    if (this.#stopped) return;
    // P-PWA-FOCUS.1: a LANE-scoped event is a different conversation, so it never folds into the master
    // transcript or the master's context gauge, and it goes ONLY to guests that asked to watch that lane.
    // No watcher means no send at all: a fleet of idle lanes must not stream tokens at a phone on cellular.
    if (lane) {
      for (const [peerId, target] of this.#watching) {
        if (target === lane) this.#transport.send({ t: "event", event, lane }, peerId);
      }
      return;
    }
    // Fold state BEFORE broadcasting so a race-y join still gets a consistent welcome. P-REMOTE.16: the
    // journal folds every conversation event (token/thinking/tool/tool-meta/block/done/no-response) into the
    // current turn and hands back that turn's seq, which rides the frame; status events fold to null.
    const seq = this.#journal.fold(event);
    if (event.type === "usage" && event.size > 0) {
      this.#contextPct = Math.min(100, Math.round((event.used / event.size) * 100));
    }
    this.#broadcast(seq === null ? { t: "event", event } : { t: "event", event, seq });
  }

  /** P-PWA-FOCUS.1: is anyone watching this lane? The lane observer asks before doing translation work. */
  laneWatched(laneId: string): boolean {
    for (const target of this.#watching.values()) if (target === laneId) return true;
    return false;
  }

  /** End the share: tell guests, drop the roster, close the socket. Idempotent. */
  stop(reason = "host ended the session"): void {
    if (this.#stopped) return;
    this.#stopped = true;
    this.#broadcast({ t: "bye", reason });
    this.#participants.clear();
    this.#transport.close();
  }

  // ── internals ────────────────────────────────────────────────────────────

  #onFrame(frame: LucidCollabFrame, fromPeer: number): void {
    if (this.#stopped) return;
    if (!isGuestFrame(frame)) return; // a host must never receive a host frame; ignore
    const guest = frame as GuestFrame;
    if (guest.t === "hello") { this.#onHello(guest, fromPeer); return; }
    // P-PWA-FOCUS.1: `watch` is a SUBSCRIPTION, not a write, so it bypasses the edit gate on purpose: a
    // view-only guest is allowed to look at a lane, it just cannot drive it. Driving still goes through
    // #onGuestWrite below and its own fail-closed checks, so watching buys no authority whatsoever.
    if (guest.t === "watch") { this.#onWatch(guest, fromPeer); return; }
    // P-PWAPUSH.1 (ADR-0793): answered with a `push-info`, never an `error` frame (a refusal here is not a
    // session problem, so it must not paint the guest's error banner).
    if (guest.t === "push") { this.#onPush(guest, fromPeer); return; }
    this.#onGuestWrite(guest, fromPeer); // prompt / abort / set-model / set-workspace (edit-gated + validated)
  }

  /** P-PWAPUSH.1 (ADR-0793): a phone manages its push subscription. Fail-closed: only a registered EDIT guest
   *  (it proved the write token) may hand the engine a subscription, because a subscription outlives the share
   *  and keeps telling that phone which agents need the user. The subscription itself arrives inside the sealed
   *  frame, so the relay never sees it; the sink re-validates its shape and push service. */
  #onPush(frame: PushFrame, fromPeer: number): void {
    const guest = this.#participants.get(fromPeer);
    const answer = (info: Omit<PushInfoFrame, "t">): void => { if (!this.#stopped) this.#transport.send({ t: "push-info", ...info }, fromPeer); };
    if (!guest || guest.access !== "edit") {
      answer({ available: false, subscribed: false, message: "Phone notifications need the full link from the desktop (this one is view only)." });
      return;
    }
    const sink = this.#push;
    if (!sink) { answer({ available: false, subscribed: false, message: "This desktop does not send phone notifications." }); return; }
    const named = typeof frame.endpoint === "string" && frame.endpoint.length <= MAX_PUSH_ENDPOINT ? frame.endpoint : "";
    let why: string | null;
    try { why = sink.blocked?.() ?? null; } catch { why = "This desktop cannot send phone notifications: its security policy could not be read."; }
    if (why) { answer({ available: false, subscribed: false, message: why }); return; }
    void (async () => {
      let vapidKey: string | null = null;
      try { vapidKey = await sink.vapidKey(); } catch { vapidKey = null; }
      if (!vapidKey) {
        answer({ available: false, subscribed: false, message: "This desktop cannot send phone notifications: its OS key vault is unavailable." });
        return;
      }
      let endpoint = named;
      let message: string | undefined;
      try {
        if (frame.op === "subscribe") {
          const sub: unknown = frame.subscription; // wire input: the declared type is a hope, not a fact
          const ep = sub && typeof sub === "object" && "endpoint" in sub ? sub.endpoint : undefined;
          endpoint = typeof ep === "string" && ep.length <= MAX_PUSH_ENDPOINT ? ep : "";
          const r = await sink.subscribe(guest, sub, frame.device);
          if (!r.ok) message = r.message ?? "The desktop refused this subscription.";
        } else if (frame.op === "unsubscribe" && endpoint) {
          sink.unsubscribe(guest, endpoint);
        }
      } catch { message = "The desktop could not update phone notifications. Try again."; }
      let paused = false;
      try { paused = !sink.enabled(); } catch { paused = true; }
      answer({ available: true, vapidKey, subscribed: endpoint ? sink.has(guest, endpoint) : false, ...(paused ? { paused } : {}), ...(message ? { message } : {}) });
    })();
  }

  /** P-COLLAB.12: a guest prompt/abort. Fail-closed: only a registered EDIT guest may drive the host; anyone
   *  else (view-only, or an unknown peer) is refused with an `error` frame and never reaches the host session. */
  #onGuestWrite(frame: Exclude<GuestFrame, HelloFrame>, fromPeer: number): void {
    const guest = this.#participants.get(fromPeer);
    if (!guest || guest.access !== "edit") {
      this.#transport.send({ t: "error", message: "you are watching read-only - the host shared a view link" }, fromPeer);
      return;
    }
    switch (frame.t) {
      case "prompt": {
        const text = (frame.text ?? "").toString();
        // P-REMOTE.8: pass through any attached image data URLs; the host re-validates them fail-closed.
        const images = Array.isArray(frame.images) ? frame.images.filter((s): s is string => typeof s === "string") : undefined;
        // P-REMOTE.12: a push-to-talk clip - re-validated HOST-side fail-closed (shape/size/mime); an
        // invalid clip is DROPPED, never trusted because the guest said so.
        const audio = validPromptAudio(frame.audio) ? frame.audio : undefined;
        // P-REMOTE.14: the transcription provenance, re-validated here (anything unknown collapses to "no
        // claim"). Then the fail-closed CUI backstop: in a STRICT session (CUI designated AND model lockdown
        // on) a prompt that says its text came from the browser vendor's CLOUD recognizer is REFUSED outright.
        // The audio already left the phone, so this cannot prevent that leak; it stops cloud-derived text from
        // entering a CUI session and makes the violation loud rather than silent. The phone's own
        // device_stt_policy refuses first; this is the host's backstop when it does not.
        const sttSource = validSttSource(frame.sttSource) ? frame.sttSource : undefined;
        const posture = this.#currentPosture();
        if (sttSource === "device-cloud" && posture.cui && posture.lockdown) {
          this.#transport.send({ t: "error", message: "this session is CUI with model lockdown on, so a cloud-transcribed voice message is refused: hold the mic button and this desktop will transcribe it offline" }, fromPeer);
          return;
        }
        if (text.trim() || (images && images.length) || audio) this.#onGuestPrompt?.(text, guest, images, audio, sttSource);
        return;
      }
      case "abort":
        this.#onGuestAbort?.(guest);
        return;
      case "set-model": {
        // P-COLLAB.14 fail-closed: only a model the host actually offered may be applied - never an arbitrary id.
        const value = (frame.value ?? "").toString();
        if (this.#options?.models.some((m) => m.value === value)) this.#onGuestSetModel?.(value, guest);
        else this.#transport.send({ t: "error", message: "that model isn't available in this session" }, fromPeer);
        return;
      }
      case "set-workspace": {
        // P-COLLAB.14 fail-closed: only a folder id the host offered may be applied; it resolves id->path locally.
        const id = (frame.id ?? "").toString();
        if (this.#options?.workspaces.some((w) => w.id === id)) this.#onGuestSetWorkspace?.(id, guest);
        else this.#transport.send({ t: "error", message: "that folder isn't available in this session" }, fromPeer);
        return;
      }
      // P-PWA-FLEET.1: fleet controls + mid-turn interjection. Edit rights were re-validated by the guard
      // above (mirroring set-model); shapes are sanitized here, and the laneId/target is validated by the
      // backend wiring (an unknown lane is refused there, fail-closed).
      case "fleet-prompt": {
        const laneId = (frame.laneId ?? "").toString();
        const text = (frame.text ?? "").toString();
        if (laneId && text.trim()) this.#onGuestFleetPrompt?.(laneId, text, guest);
        return;
      }
      case "fleet-stop": {
        const laneId = (frame.laneId ?? "").toString();
        if (laneId) this.#onGuestFleetStop?.(laneId, guest);
        return;
      }
      case "fleet-answer": {
        const laneId = (frame.laneId ?? "").toString();
        // Fail-closed on junk scope: anything but the two known values collapses to undefined ("once").
        const scope = frame.scope === "once" || frame.scope === "session" ? frame.scope : undefined;
        if (laneId) this.#onGuestFleetAnswer?.(laneId, frame.allow === true, scope, guest);
        return;
      }
      case "interject": {
        const target = (frame.target ?? "").toString();
        const text = (frame.text ?? "").toString();
        if (target && text.trim()) this.#onGuestInterject?.(target, text, guest);
        return;
      }
    }
  }

  #onHello(hello: HelloFrame, fromPeer: number): void {
    if (hello.protocol !== COLLAB_PROTOCOL_VERSION) {
      // Refuse a mismatched guest explicitly - do not guess a wire shape (fail-closed).
      this.#transport.send(
        { t: "error", message: `protocol mismatch: host speaks v${COLLAB_PROTOCOL_VERSION}, guest sent v${hello.protocol}` },
        fromPeer,
      );
      return;
    }
    // Phase 1 is view-only: a guest is read-only unless writes are explicitly enabled AND it proves the token.
    const canWrite = this.#allowGuestWrite && this.#writeTokenValid(hello.writeToken);
    const participant: CollabParticipant = {
      peerId: fromPeer,
      name: cleanName(hello.name) || `guest-${fromPeer}`,
      role: "guest",
      access: canWrite ? "edit" : "view",
    };
    this.#participants.set(fromPeer, participant);
    this.#onParticipant?.("join", participant); // P-COLLAB.18: host-authoritative join audit

    // P-REMOTE.16: a RECONNECTING guest says the highest settled seq it holds, and gets only what came after
    // (plus the in-flight turn). Fail-closed on the claim: anything but a finite non-negative integer is
    // treated as a fresh join, which replays the recent window and never trusts a junk cursor.
    const claimed: unknown = hello.since; // wire input: the declared type is a hope, not a fact
    const since = typeof claimed === "number" && Number.isInteger(claimed) && claimed >= 0 ? claimed : undefined;
    const replay = this.#replay(since);
    // Unicast the welcome to the joiner, then refresh everyone's roster.
    this.#transport.send(
      {
        t: "welcome",
        protocol: COLLAB_PROTOCOL_VERSION,
        header: this.#header,
        transcript: replay.turns,
        participants: this.participants(),
        readOnly: !canWrite,
        posture: this.#currentPosture(), // P-REMOTE.14: the guest decides device-STT from this, fail-closed
        ...(since === undefined ? {} : { since }),
        ...(replay.complete ? {} : { complete: false }),
      },
      fromPeer,
    );
    this.#broadcastState();
    // P-COLLAB.14: an EDIT guest also gets the pickable model + already-used-folder allowlists (unicast). A
    // view guest never does, so it never learns the host's other project names.
    if (canWrite && this.#options) this.#transport.send({ t: "options", options: this.#options }, fromPeer);
  }

  #onControl(msg: RelayControlMessage): void {
    if (this.#stopped) return;
    if (msg.t === "peer-left") {
      const gone = this.#participants.get(msg.peer);
      this.#watching.delete(msg.peer); // P-PWA-FOCUS.1: a departed peer must not keep a lane subscription alive
      if (this.#participants.delete(msg.peer)) {
        if (gone) this.#onParticipant?.("leave", gone); // P-COLLAB.18: host-authoritative leave audit
        this.#broadcastState();
      }
    }
    // `peer-joined` is informational; the guest's own `hello` is what registers it (with its name + token).
  }

  #writeTokenValid(presented: string | undefined): boolean {
    if (!this.#writeTokenB64 || !presented) return false;
    return timingSafeEqualStr(presented, this.#writeTokenB64);
  }

  /** P-REMOTE.14: the host's stance, read FRESH per call so a session mode flip lands on the very next push.
   *  Fail-closed: no callback, or one that throws, yields the strictest posture, never a permissive guess. */
  #currentPosture(): { cui: boolean; lockdown: boolean } {
    if (!this.#posture) return { cui: true, lockdown: true };
    try {
      const p = this.#posture();
      return { cui: p.cui !== false, lockdown: p.lockdown !== false };
    } catch { return { cui: true, lockdown: true }; }
  }

  /** P-REMOTE.16: the welcome transcript. A fresh join (no `since`) gets the last `transcriptLimit` settled
   *  turns + the live one; a reconnect gets every retained turn after `since` + the live one. Either way the
   *  replay is bounded under the relay frame budget; `complete` is false when the journal no longer covers
   *  every turn after `since` OR the bounder had to drop whole turns to fit. */
  #replay(since: number | undefined): { turns: CollabTranscriptTurn[]; complete: boolean } {
    const r = this.#journal.since(since);
    let turns = r.turns;
    if (since === undefined) {
      const last = turns[turns.length - 1];
      const live = last?.live ? last : null;
      const settled = live ? turns.slice(0, -1) : turns;
      turns = settled.slice(-this.#transcriptLimit);
      if (live) turns.push(live);
    }
    const bounded = boundTranscript(turns);
    return { turns: bounded.turns, complete: r.complete && !bounded.trimmed };
  }

  /** P-PWA-FOCUS.1: which conversation each guest is looking at, by peerId. Absent or "master" = the master
   *  session, which is every pre-focus guest, so the default costs nothing. Cleared when the peer leaves. */
  readonly #watching = new Map<number, string>();

  #onWatch(frame: { target: string }, fromPeer: number): void {
    if (!this.#participants.has(fromPeer)) return; // never introduced itself: nothing to subscribe
    const target = (frame.target ?? "").toString().trim();
    if (!target || target === "master") { this.#watching.delete(fromPeer); return; } // back to the master stream
    this.#watching.set(fromPeer, target);
    // Answer with what the lane has SAID so far, not just what it says next: switching to a lane that has
    // been working for ten minutes must not look like an empty conversation. The lane engine already keeps a
    // bounded transcript for its respawn replay, so this reuses that memory rather than retaining more.
    // No provider (an older wiring) means no replay, and the live stream still arrives - never a crash.
    // P-REMOTE.16: the lane replay is RICH (thinking/tools/error + a trailing live turn) and bounded under the
    // relay frame budget the same way a welcome is. Lane turns carry no seq: a lane-sync replaces the lane.
    const transcript = boundTranscript(this.#laneTranscript?.(target) ?? []).turns;
    this.#transport.send({ t: "lane-sync", lane: target, transcript }, fromPeer);
  }

  #broadcast(frame: LucidCollabFrame): void {
    this.#transport.send(frame, 0);
  }

  #broadcastState(): void {
    this.#broadcast({ t: "state", participants: this.participants(), model: this.#model, contextPct: this.#contextPct, posture: this.#currentPosture() });
  }
}

// ── helpers (pure) ───────────────────────────────────────────────────────────

/** Sanitize a guest-supplied display name: strip control chars, collapse whitespace, cap length. */
function cleanName(name: string | undefined): string {
  return (name ?? "")
    .replace(/[\u0000-\u001f\u007f]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, MAX_NAME_LEN);
}

function b64url(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Length-independent string compare - avoids leaking the write token via early-exit timing. */
function timingSafeEqualStr(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}
