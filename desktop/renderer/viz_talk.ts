// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/viz_talk.ts - P-WORLDS.TALK1 (ADR-0708): talk with a figure about its work.
//
// The node panel's Talk mode (viz_view owns the panel and its Talk | Direct tabs; this module owns the Talk pane).
// The user asks the figure a question; /api/agent-talk (agent_talk_service.ts) answers IN FIRST PERSON as that agent,
// explained like to a 5th grader, from that agent's own work only (scanned, fenced, fail-closed on the server). The
// reply is spoken with the figure's voice and may PROPOSE redirecting it: a card the user sends, through the panel's
// own prompt path (an idle agent takes it, a busy one stages it; a subagent's goes to its parent, Main's through the
// composer). Nothing runs without that press.
//
// VOICE. Each figure has a voice (viz_voice.ts): one the user pinned, or one picked to match the figure's
// presentation in a world, stable per figure. The engines and their readiness come from /api/voices (Settings >
// Voice: Kokoro on this machine, a self-hosted dots.tts box, OpenAI, ElevenLabs with its key). With no engine ready
// the pane says so and offers Set up voices (Settings > Voice). The mic records one utterance through the configured
// speech-to-text engine (/api/transcribe) and sends it as the question.
//
// One conversation per figure, kept while LUCID runs. Closing the panel stops the audio and the mic.

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { popover } from "./ui.ts";
import { tipValue } from "./tip_text.ts";
import { bridge, type TtsEngineView } from "./bridge.ts";
import { clipToWav16kMono } from "./audio_clip.ts";
import { sttFailureMessage } from "./dictation.ts";
import { uiPrefs } from "./ui_prefs.ts";
import { loadVoicePrefs, pickVoice, saveVoicePrefs, voiceOptions, withSpeak, withVoice, type VoiceOption, type VoicePick, type VoicePrefs } from "./viz_voice.ts";
import type { AskAction } from "../ask_lucid_actions.ts";
import type { TalkReply, TalkTarget, TalkTurn } from "../agent_talk_service.ts";
import type { TtsProviderId } from "../../harness/voice/catalog.ts";
import type { Presentation } from "./viz_cast.ts";
import type { VizKind } from "./viz_model.ts";

/** What the panel knows about the figure being talked to. */
export interface TalkFigure {
  id: string;
  kind: VizKind;
  name: string;
  /** A subagent's parent (a lane, or Main); null otherwise. */
  parentId: string | null;
  parentName: string | null;
  parentKind: VizKind | null;
  /** A subagent's run name (/api/subagents); null when it was not reported yet. */
  runName: string | null;
  /** The agent has ended: it can still explain its work, but a redirect cannot reach it. */
  ended: boolean;
  /** A simulated Visualize demo figure (?vizDemo=1): `sample` describes it, nothing is sent to it. */
  demo: boolean;
  sample: string;
  /** In a world, the figure's cast presentation; null in the built-in styles. */
  presentation: Presentation | null;
}

export interface TalkHost {
  figure(id: string): TalkFigure | null;
  /** Send `text` as a prompt to the figure the card redirects (the panel's prompt path); the status line to show. */
  redirect(fig: TalkFigure, text: string): Promise<string>;
  /** Settings > Voice (above Visualize). */
  openVoiceSettings(): void;
}

export interface TalkView {
  /** Show `id`'s conversation and focus the question box. */
  open(id: string): void;
  /** Stop the audio and the mic, close the voice menu. */
  close(): void;
  /** Esc: close the voice menu, else drop a recording in progress; false when there was neither. */
  escape(): boolean;
  /** Load the engines and voices (once a minute at most); the hover card and the voice row read them. */
  prime(): void;
  /** The hover card's talk line (escaped HTML), or "" when the figure is gone. */
  tipLine(id: string): string;
  /** The probe's view of the open conversation. */
  probe(): TalkProbe;
}

export interface TalkProbe {
  id: string | null;
  turns: { role: "user" | "agent"; text: string; actions: number; followups: number; error: boolean }[];
  busy: boolean;
  voice: { name: string; voiceId: string; provider: string; gender: string | null; auto: boolean } | null;
  voicesOff: boolean;
  speaking: boolean;
  listening: boolean;
}

interface Turn { role: "user" | "agent"; text: string; error?: boolean; actions?: AskAction[]; followups?: string[]; sent?: Record<number, string>; model?: string }
interface Convo { turns: Turn[]; busy: boolean }

const HISTORY_MAX = 12;
const MIC_MAX_MS = 30_000;
const VOICES_TTL_MS = 60_000;

const tipAttr = (title: string, desc: string): string => esc(tipValue(title, desc));
const who = (f: TalkFigure): string => (f.kind === "hub" ? "Main" : f.name);

/** PURE: the server target for a figure. A subagent's run is found under its parent (Main's: "main"). */
export function talkTarget(f: TalkFigure): TalkTarget {
  if (f.demo) return { kind: "sample", name: who(f), laneId: f.id, sample: f.sample };
  if (f.kind === "hub") return { kind: "main", name: "Main" };
  if (f.kind === "agent") return { kind: "lane", name: f.name, laneId: f.id };
  return { kind: "subagent", name: f.name, laneId: f.parentKind === "hub" || !f.parentId ? "main" : f.parentId, runName: f.runName ?? f.name };
}

/** PURE: the earlier turns worth sending back: the last HISTORY_MAX that were answered (errors are not history). */
export function talkHistory(turns: readonly Turn[]): TalkTurn[] {
  return turns.filter((t) => !t.error && t.text.trim()).slice(-HISTORY_MAX).map((t) => ({ role: t.role, text: t.text }));
}

/** PURE: the starter questions for a figure with no conversation yet. */
export function starters(f: TalkFigure): string[] {
  if (f.kind === "subagent") return ["What job did you get?", "How is it going?", `How are you helping ${f.parentName ?? "your team"}?`];
  return ["What are you working on?", "What is the hardest part?", "What will you do next?"];
}

export function mountTalk(root: HTMLElement, host: TalkHost): TalkView {
  root.innerHTML = `<div class="viz-talk-voice" data-viz-talk-voice></div>
    <div class="viz-talk-log" data-viz-talk-log aria-live="polite"></div>
    <form class="fleet-compose viz-panel-ask viz-talk-form" data-viz-talk-form>
      <button type="button" class="fleet-card-btn viz-talk-mic" data-viz-talk-mic aria-pressed="false"></button>
      <textarea class="fleet-input" data-viz-talk-input rows="1" spellcheck="true"></textarea>
      <button type="submit" class="fleet-card-btn fleet-send" data-viz-talk-send aria-label="Ask">${icon("send", 13)}</button>
    </form>
    <p class="viz-panel-note viz-talk-note" data-viz-talk-note role="status" hidden></p>`;
  const q = <T extends HTMLElement>(sel: string): T => root.querySelector(sel) as T;
  const voiceRow = q<HTMLElement>("[data-viz-talk-voice]");
  const log = q<HTMLElement>("[data-viz-talk-log]");
  const input = q<HTMLTextAreaElement>("[data-viz-talk-input]");
  const mic = q<HTMLButtonElement>("[data-viz-talk-mic]");
  const send = q<HTMLButtonElement>("[data-viz-talk-send]");
  const note = q<HTMLElement>("[data-viz-talk-note]");

  const convos = new Map<string, Convo>();
  let openId: string | null = null;
  let voicePrefs: VoicePrefs = loadVoicePrefs(uiPrefs);
  let menu: { node: HTMLElement; close: () => void; reposition: () => void } | null = null;
  let menuEngine: TtsProviderId | null = null;
  // The engines, the configured one, and each loaded engine's voices as options.
  const voices = { at: 0, loading: null as Promise<void> | null, configured: null as TtsProviderId | null, engines: [] as TtsEngineView[], lists: new Map<TtsProviderId, VoiceOption[]>(), notes: new Map<TtsProviderId, string>() };
  let audio: { el: HTMLAudioElement; url: string; id: string } | null = null;
  let rec: { mr: MediaRecorder; stream: MediaStream; chunks: Blob[]; id: string; timer: number } | null = null;
  let transcribing = false;

  const convo = (id: string): Convo => {
    let c = convos.get(id);
    if (!c) { c = { turns: [], busy: false }; convos.set(id, c); }
    return c;
  };
  const ready = (p: TtsProviderId): boolean => voices.engines.some((e) => e.id === p && e.ready);
  /** The engine a figure with no pin speaks with: the configured one when it is ready, else the first ready one. */
  const autoEngine = (): TtsProviderId | null => (voices.configured && ready(voices.configured) ? voices.configured : (voices.engines.find((e) => e.ready)?.id ?? null));
  const voicesOff = (): boolean => voices.at > 0 && autoEngine() === null;

  async function loadList(p: TtsProviderId): Promise<void> {
    const r = await bridge.voices(p).catch(() => null);
    if (!r) return;
    voices.lists.set(p, voiceOptions(p, r.voices));
    if (r.note) voices.notes.set(p, r.note); else voices.notes.delete(p);
  }

  function prime(): void {
    if (voices.loading || (voices.at > 0 && Date.now() - voices.at < VOICES_TTL_MS)) return;
    voices.loading = (async () => {
      const r = await bridge.voices().catch(() => null);
      if (r) {
        voices.configured = r.provider as TtsProviderId;
        voices.engines = r.engines;
        voices.lists.set(r.provider as TtsProviderId, voiceOptions(r.provider as TtsProviderId, r.voices));
        // the engine figures fall back to, and every engine a pinned voice is on
        const want = new Set<TtsProviderId>();
        const a = autoEngine();
        if (a) want.add(a);
        for (const v of Object.values(voicePrefs.pinned)) if (ready(v.provider)) want.add(v.provider);
        await Promise.all([...want].filter((p) => !voices.lists.has(p) || p !== voices.configured).map(loadList));
      }
      voices.at = Date.now();
    })().finally(() => { voices.loading = null; paintVoice(); });
  }

  /** The voice `f` speaks with now, or null (voices off, or not loaded yet). */
  function voiceOf(f: TalkFigure): VoicePick | null {
    const pin = voicePrefs.pinned[f.id];
    if (pin && ready(pin.provider)) {
      const v = voices.lists.get(pin.provider)?.find((o) => o.voiceId === pin.voiceId);
      if (v) return { voice: v, auto: false };
    }
    const a = autoEngine();
    return a ? pickVoice(f.id, f.presentation, voicePrefs, voices.lists.get(a) ?? []) : null;
  }

  function setPrefs(next: VoicePrefs): void {
    voicePrefs = next;
    saveVoicePrefs(uiPrefs, next);
    paintVoice();
    paintMenu();
  }

  function setNote(text: string, settings = false): void {
    note.hidden = !text;
    note.innerHTML = text ? `${esc(text)}${settings ? ` <button type="button" class="viz-talk-link" data-viz-talk-settings>Open voice settings</button>` : ""}` : "";
  }

  // ------------------------------------------------------------------------------------------------- painting

  function paintVoice(): void {
    const f = openId ? host.figure(openId) : null;
    if (!f) { voiceRow.innerHTML = ""; return; }
    let html: string;
    if (voices.at === 0) html = `<span class="viz-talk-vline">Loading voices\u2026</span>`;
    else if (voicesOff()) {
      html = `<span class="viz-talk-vline">Voices are off, so ${esc(who(f))} answers in text.</span>
        <button type="button" class="btn-mini orbit-btn" data-viz-talk-settings data-tip="${tipAttr("Set up voices", "Opens Settings > Voice: Kokoro speaks on this machine with no key, a dots.tts box serves your own voices, and OpenAI or ElevenLabs work with their API keys.")}">${icon("sliders", 12)} Set up voices</button>`;
    } else {
      const pick = voiceOf(f);
      const name = pick ? pick.voice.name : "No voice";
      const sub = pick ? (pick.auto ? (f.presentation && pick.voice.gender ? "picked to match" : "picked for you") : "your pick") : "";
      const on = voicePrefs.speak;
      html = `<button type="button" class="viz-talk-vchip" data-viz-talk-voicemenu aria-haspopup="true" data-tip="${tipAttr(`${who(f)}'s voice`, "Pick the voice this agent speaks with, from any engine that is ready. Automatic matches the figure.")}">${icon("volume", 12)}<b>${esc(name)}</b>${sub ? `<span>${esc(sub)}</span>` : ""}${icon("chevronDown", 10)}</button>
        <button type="button" class="viz-talk-speak${on ? " on" : ""}" data-viz-talk-speak aria-pressed="${on}" data-tip="${tipAttr(on ? "Speaking replies" : "Replies in text only", on ? "Each answer is read aloud. Click to stop reading answers aloud." : "Click to read each answer aloud.")}">${on ? "Read aloud" : "Muted"}</button>`;
    }
    if (voiceRow.innerHTML !== html) voiceRow.innerHTML = html;
  }

  function turnHtml(f: TalkFigure, t: Turn, i: number): string {
    if (t.role === "user") return `<div class="viz-talk-turn me" data-viz-talk-turn="${i}"><p>${esc(t.text)}</p></div>`;
    const paras = t.text.split(/\n{2,}/).map((p) => `<p>${esc(p.trim())}</p>`).join("");
    const acts = (t.actions ?? []).map((a, n) => {
      if (a.kind !== "prompt_lane") return "";
      const done = t.sent?.[n];
      const target = f.kind === "subagent" ? (f.parentKind === "hub" ? "Main" : (f.parentName ?? "its parent")) : who(f);
      return `<div class="viz-talk-act" data-viz-talk-act="${i}:${n}">
        <span class="viz-talk-act-h">Ask ${esc(target)} to</span><p>${esc(a.params.text)}</p>
        ${done ? `<span class="viz-talk-act-done">${esc(done)}</span>` : `<div class="viz-talk-act-row">
          <button type="button" class="btn-mini orbit-btn viz-talk-run" data-viz-talk-run="${i}:${n}"${f.ended && f.kind !== "subagent" ? " disabled" : ""} data-tip="${tipAttr("Send this prompt", f.ended && f.kind !== "subagent" ? `${who(f)} has ended. Respawn it from the Fleet panel first.` : `${target} gets it as a prompt: right away when idle, or staged until its turn ends.`)}">Send to ${esc(target)}</button>
          <button type="button" class="btn-mini orbit-btn" data-viz-talk-skip="${i}:${n}">Not now</button></div>`}
      </div>`;
    }).join("");
    const chips = i === convo(f.id).turns.length - 1 && t.followups?.length
      ? `<div class="viz-talk-chips">${t.followups.map((x) => `<button type="button" class="viz-chip" data-viz-talk-ask="${esc(x)}">${esc(x)}</button>`).join("")}</div>` : "";
    const replay = !t.error && !voicesOff() && voices.at > 0
      ? `<button type="button" class="viz-talk-replay" data-viz-talk-replay="${i}" aria-label="Read this answer aloud" data-tip="${tipAttr("Read aloud", "Hear this answer again.")}">${icon("volume", 11)}</button>` : "";
    return `<div class="viz-talk-turn them${t.error ? " err" : ""}" data-viz-talk-turn="${i}"><span class="viz-talk-who"><span>${esc(who(f))}</span>${replay}</span>${paras}${acts}${chips}</div>`;
  }

  function paintLog(): void {
    const f = openId ? host.figure(openId) : null;
    if (!f) { log.innerHTML = ""; return; }
    const c = convo(f.id);
    let html: string;
    if (!c.turns.length) {
      const intro = f.demo ? `${who(f)} is a demo figure, so its answers are make-believe.` : `Ask ${who(f)} about its work. It answers in simple words, like it would explain it to a 5th grader.`;
      html = `<p class="viz-talk-empty">${esc(intro)}</p><div class="viz-talk-chips">${starters(f).map((x) => `<button type="button" class="viz-chip" data-viz-talk-ask="${esc(x)}">${esc(x)}</button>`).join("")}</div>`;
    } else {
      html = c.turns.map((t, i) => turnHtml(f, t, i)).join("") + (c.busy ? `<div class="viz-talk-turn them busy"><span class="viz-talk-who"><span>${esc(who(f))}</span></span><p class="viz-talk-dots" aria-label="Thinking"><i></i><i></i><i></i></p></div>` : "");
    }
    if (log.innerHTML !== html) { log.innerHTML = html; log.scrollTop = log.scrollHeight; }
  }

  function paintCompose(): void {
    const f = openId ? host.figure(openId) : null;
    if (!f) return;
    const busy = convo(f.id).busy;
    const place = `Ask ${who(f)} about ${f.kind === "hub" ? "the main work" : "its work"}\u2026`;
    input.placeholder = place;
    input.setAttribute("aria-label", place);
    send.disabled = busy;
    const listening = !!rec && rec.id === f.id;
    mic.innerHTML = icon("mic", 13);
    mic.classList.toggle("on", listening || transcribing);
    mic.setAttribute("aria-pressed", String(listening));
    mic.setAttribute("aria-label", listening ? "Stop and send" : "Speak your question");
    mic.setAttribute("data-tip", listening ? tipValue("Listening", "Click again to stop; what you said is sent.") : transcribing ? tipValue("Writing down what you said\u2026", "") : tipValue("Speak", "Ask out loud. Uses the speech-to-text engine in Settings > Voice."));
    mic.disabled = busy || transcribing;
  }

  function paint(): void { paintVoice(); paintLog(); paintCompose(); }

  // ------------------------------------------------------------------------------------------------- talking

  async function ask(text: string): Promise<void> {
    const f = openId ? host.figure(openId) : null;
    const question = text.trim();
    if (!f || !question) return;
    const c = convo(f.id);
    if (c.busy) return;
    stopAudio();
    const history = talkHistory(c.turns);
    c.turns.push({ role: "user", text: question });
    c.busy = true;
    setNote("");
    if (input.value.trim() === question) { input.value = ""; input.style.height = ""; }
    paint();
    const r: TalkReply | null = await bridge.agentTalk({ text: question, history, target: talkTarget(f) }).catch(() => null);
    c.busy = false;
    if (!r || !r.ok || !r.reply) c.turns.push({ role: "agent", text: r?.error || "I could not answer just now. Try again in a moment.", error: true });
    else c.turns.push({ role: "agent", text: r.reply, actions: r.actions, followups: r.followups ?? [], sent: {}, ...(r.model ? { model: r.model } : {}) });
    if (openId === f.id) {
      paint();
      const last = c.turns[c.turns.length - 1];
      if (last && !last.error && voicePrefs.speak) void speak(f, last.text);
    }
  }

  async function speak(f: TalkFigure, text: string): Promise<void> {
    const pick = voiceOf(f);
    if (!pick) return;
    stopAudio();
    const r = await bridge.speak(text.slice(0, 8000), pick.voice.voiceId, pick.voice.provider).catch(() => null);
    if (openId !== f.id) return;
    if (!r?.audioB64) { setNote(r?.note ? `Could not speak: ${r.note}` : "Could not speak this answer.", true); return; }
    const bin = atob(r.audioB64);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const url = URL.createObjectURL(new Blob([bytes], { type: r.mime || "audio/mpeg" }));
    const el = new Audio(url);
    audio = { el, url, id: f.id };
    el.addEventListener("ended", () => { if (audio?.el === el) stopAudio(); });
    void el.play().catch(() => { if (audio?.el === el) stopAudio(); });
  }

  function stopAudio(): void {
    if (!audio) return;
    audio.el.pause();
    URL.revokeObjectURL(audio.url);
    audio = null;
  }

  async function startMic(): Promise<void> {
    const f = openId ? host.figure(openId) : null;
    if (!f || rec || transcribing) return;
    stopAudio();
    let stream: MediaStream;
    try { stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } }); }
    catch { setNote("The microphone is not available. Allow it for LUCID, then try again.", true); return; }
    const mime = typeof MediaRecorder !== "undefined" && MediaRecorder.isTypeSupported("audio/webm") ? "audio/webm" : "";
    const mr = mime ? new MediaRecorder(stream, { mimeType: mime }) : new MediaRecorder(stream);
    const r = { mr, stream, chunks: [] as Blob[], id: f.id, timer: window.setTimeout(() => stopMic(true), MIC_MAX_MS) };
    rec = r;
    mr.addEventListener("dataavailable", (e) => { if (e.data.size) r.chunks.push(e.data); });
    mr.addEventListener("stop", () => { void heard(r); });
    mr.start();
    setNote("Listening\u2026 click the mic again when you are done.");
    paintCompose();
  }

  function stopMic(sendIt: boolean): void {
    const r = rec;
    if (!r) return;
    rec = null;
    window.clearTimeout(r.timer);
    if (!sendIt) r.chunks.length = 0;
    if (r.mr.state !== "inactive") r.mr.stop(); else void heard(r);
    for (const t of r.stream.getTracks()) t.stop();
    paintCompose();
  }

  async function heard(r: { chunks: Blob[]; id: string; mr: MediaRecorder }): Promise<void> {
    if (!r.chunks.length) { setNote(""); paintCompose(); return; }
    transcribing = true;
    setNote("Writing down what you said\u2026");
    paintCompose();
    const wav = await clipToWav16kMono(new Blob(r.chunks, { type: r.mr.mimeType || "audio/webm" }));
    let text = "";
    let failure: string | null = "The recording could not be read. Try again.";
    if (wav) {
      const b64 = await blobBase64(wav);
      const res = await bridge.transcribe(b64, "audio/wav").catch(() => null);
      failure = sttFailureMessage(res);
      text = res?.text.trim() ?? "";
    }
    transcribing = false;
    if (openId !== r.id) { paintCompose(); return; }
    if (failure) { setNote(failure, true); paintCompose(); return; }
    setNote(text ? "" : "I did not hear anything. Try again a little closer to the mic.");
    paintCompose();
    if (text) void ask(text);
  }

  // ------------------------------------------------------------------------------------------------- voice menu

  function openMenu(anchor: HTMLElement): void {
    if (menu) { menu.close(); menu = null; return; }
    const f = openId ? host.figure(openId) : null;
    if (!f) return;
    menuEngine = voiceOf(f)?.voice.provider ?? autoEngine();
    const p = popover(anchor, `<div class="viz-vmenu viz-talk-vmenu" data-viz-talk-vroot></div>`, () => { if (menu?.node === p.node) menu = null; });
    menu = p;
    p.node.addEventListener("click", (ev) => onMenuClick(ev));
    paintMenu();
    (p.node.querySelector<HTMLElement>("button[aria-pressed=true]") ?? p.node.querySelector<HTMLElement>("button"))?.focus({ preventScroll: true });
  }

  function paintMenu(): void {
    const root2 = menu?.node.querySelector<HTMLElement>("[data-viz-talk-vroot]");
    const f = openId ? host.figure(openId) : null;
    if (!menu || !root2 || !f) return;
    const pin = voicePrefs.pinned[f.id];
    const engines = voices.engines.filter((e) => e.ready);
    const eng = menuEngine && ready(menuEngine) ? menuEngine : (engines[0]?.id ?? null);
    const list = eng ? (voices.lists.get(eng) ?? null) : null;
    const pick = voiceOf(f);
    const row = (o: VoiceOption): string => {
      const on = !!pin && pin.provider === o.provider && pin.voiceId === o.voiceId;
      // the gender word, unless the engine's category already says it ("american female")
      const g = o.gender && !new RegExp(`\\b${o.gender}\\b`, "i").test(o.category ?? "") ? o.gender : "";
      const meta = [g, o.category].filter(Boolean).join(", ");
      return `<button type="button" class="viz-talk-vopt${on ? " on" : ""}" data-viz-talk-pick="${esc(o.voiceId)}" data-engine="${esc(o.provider)}" aria-pressed="${on}"><b>${esc(o.name)}</b>${meta ? `<span>${esc(meta)}</span>` : ""}</button>`;
    };
    const auto = !pin;
    root2.innerHTML = `<div class="viz-vmenu-h" title="${esc(who(f))}'s voice">${esc(who(f))}'s voice</div>
      <div class="viz-vmenu-row"><button type="button" class="viz-talk-vopt${auto ? " on" : ""}" data-viz-talk-pick="" aria-pressed="${auto}"><b>Automatic</b><span>${esc(auto && pick ? `${pick.voice.name} now` : f.presentation ? "matches the figure" : "one voice per agent")}</span></button></div>
      ${engines.length > 1 ? `<div class="viz-vmenu-h">Engine</div><div class="viz-seg viz-talk-engines">${engines.map((e) => `<button type="button" class="${e.id === eng ? "on" : ""}" data-viz-talk-engine="${esc(e.id)}" aria-pressed="${e.id === eng}" title="${esc(e.blurb)}">${esc(e.label)}</button>`).join("")}</div>` : ""}
      <div class="viz-vmenu-h">Voices</div>
      <div class="viz-talk-vlist">${list === null ? `<p class="viz-cast-note">Loading\u2026</p>` : list.length ? list.map(row).join("") : `<p class="viz-cast-note">${esc((eng && voices.notes.get(eng)) || "This engine listed no voices.")}</p>`}</div>
      <div class="viz-vmenu-row"><button type="button" class="btn-mini orbit-btn" data-viz-talk-settings>${icon("sliders", 12)} Voice settings</button></div>
      <p class="viz-cast-note">The voice follows ${esc(who(f))} across worlds and restarts.</p>`;
    if (eng && list === null) void loadList(eng).then(paintMenu);
    menu.reposition();
  }

  function onMenuClick(ev: Event): void {
    const t = ev.target as HTMLElement;
    const f = openId ? host.figure(openId) : null;
    if (!f) return;
    const e = t.closest<HTMLElement>("[data-viz-talk-engine]");
    if (e) { menuEngine = e.dataset.vizTalkEngine as TtsProviderId; paintMenu(); return; }
    const p = t.closest<HTMLElement>("[data-viz-talk-pick]");
    if (p) {
      const id = p.dataset.vizTalkPick ?? "";
      setPrefs(withVoice(voicePrefs, f.id, id ? { provider: p.dataset.engine as TtsProviderId, voiceId: id } : null));
      const pick = voiceOf(f);
      if (pick) void speak(f, `Hi, I am ${who(f)}. This is how I sound.`);
      return;
    }
    if (t.closest("[data-viz-talk-settings]")) { menu?.close(); menu = null; host.openVoiceSettings(); }
  }

  // ------------------------------------------------------------------------------------------------- events

  root.addEventListener("submit", (ev) => { ev.preventDefault(); void ask(input.value); });
  input.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && !ev.shiftKey && !ev.isComposing) { ev.preventDefault(); void ask(input.value); }
  });
  input.addEventListener("input", () => { input.style.height = ""; input.style.height = `${Math.min(input.scrollHeight, 96)}px`; });
  root.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    const f = openId ? host.figure(openId) : null;
    if (!f) return;
    const a = t.closest<HTMLElement>("[data-viz-talk-ask]");
    if (a) { void ask(a.dataset.vizTalkAsk ?? ""); return; }
    if (t.closest("[data-viz-talk-mic]")) { if (rec) stopMic(true); else void startMic(); return; }
    const vm = t.closest<HTMLElement>("[data-viz-talk-voicemenu]");
    if (vm) { openMenu(vm); return; }
    if (t.closest("[data-viz-talk-speak]")) { setPrefs(withSpeak(voicePrefs, !voicePrefs.speak)); if (!voicePrefs.speak) stopAudio(); paintLog(); return; }
    if (t.closest("[data-viz-talk-settings]")) { host.openVoiceSettings(); return; }
    const rp = t.closest<HTMLElement>("[data-viz-talk-replay]");
    if (rp) { const turn = convo(f.id).turns[Number(rp.dataset.vizTalkReplay)]; if (turn) void speak(f, turn.text); return; }
    const run = t.closest<HTMLButtonElement>("[data-viz-talk-run]");
    if (run && !run.disabled) { void runAct(f, run.dataset.vizTalkRun ?? "", run); return; }
    const skip = t.closest<HTMLElement>("[data-viz-talk-skip]");
    if (skip) { mark(f, skip.dataset.vizTalkSkip ?? "", "Not sent."); return; }
  });

  function mark(f: TalkFigure, key: string, text: string): void {
    const [ti, ai] = key.split(":").map(Number);
    const turn = convo(f.id).turns[ti ?? -1];
    if (!turn || ai === undefined) return;
    turn.sent = { ...(turn.sent ?? {}), [ai]: text };
    paintLog();
  }

  async function runAct(f: TalkFigure, key: string, btn: HTMLButtonElement): Promise<void> {
    const [ti, ai] = key.split(":").map(Number);
    const a = convo(f.id).turns[ti ?? -1]?.actions?.[ai ?? -1];
    if (!a || a.kind !== "prompt_lane") return;
    btn.disabled = true;
    const status = await host.redirect(f, a.params.text);
    mark(f, key, status);
  }

  return {
    open(id) {
      if (openId !== id) { stopMic(false); stopAudio(); setNote(""); input.value = ""; input.style.height = ""; if (menu) { menu.close(); menu = null; } }
      openId = id;
      prime();
      paint();
      input.focus({ preventScroll: true });
    },
    close() {
      stopMic(false);
      stopAudio();
      if (menu) { menu.close(); menu = null; }
      openId = null;
    },
    escape() {
      if (menu) { menu.close(); menu = null; return true; }
      if (rec) { stopMic(false); setNote(""); return true; }
      return false;
    },
    prime,
    tipLine(id) {
      const f = host.figure(id);
      if (!f) return "";
      const badge = `<i class="viz-tip-badge">${icon("volume", 10)}Talk</i>`;
      if (voices.at === 0) return `<span class="viz-tip-talk">${badge}Click to talk with ${esc(who(f))} about its work.</span>`;
      if (voicesOff()) return `<span class="viz-tip-talk">${badge}Click to talk. Voices are off: set them up from Talk.</span>`;
      const pick = voiceOf(f);
      if (!pick) return `<span class="viz-tip-talk">${badge}Click to talk with ${esc(who(f))}.</span>`;
      return `<span class="viz-tip-talk">${badge}Voice: ${esc(pick.voice.name)}${pick.auto ? ", picked automatically" : ""}. Click to talk; change the voice in Talk.</span>`;
    },
    probe() {
      const f = openId ? host.figure(openId) : null;
      const c = openId ? convos.get(openId) : undefined;
      const pick = f ? voiceOf(f) : null;
      return {
        id: openId,
        turns: (c?.turns ?? []).map((t) => ({ role: t.role, text: t.text, actions: t.actions?.length ?? 0, followups: t.followups?.length ?? 0, error: !!t.error })),
        busy: !!c?.busy,
        voice: pick ? { name: pick.voice.name, voiceId: pick.voice.voiceId, provider: pick.voice.provider, gender: pick.voice.gender, auto: pick.auto } : null,
        voicesOff: voicesOff(),
        speaking: !!audio,
        listening: !!rec,
      };
    },
  };
}

/** A blob as base64 (no data: prefix). */
function blobBase64(b: Blob): Promise<string> {
  const { promise, resolve } = Promise.withResolvers<string>();
  const fr = new FileReader();
  fr.onload = () => { const s = String(fr.result ?? ""); resolve(s.slice(s.indexOf(",") + 1)); };
  fr.onerror = () => resolve("");
  fr.readAsDataURL(b);
  return promise;
}
