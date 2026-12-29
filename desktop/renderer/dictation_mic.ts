// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/dictation_mic.ts - P-STT.LANE1 (ADR-0754): the mic behind every prompt bar's Dictate button.
//
// P-VOICE.1 (ADR-0115), P-STT.3/.4: fluid live dictation, moved out of app.ts so the main composer, the Fleet lane
// cards, the Agent Worlds panel and Ask Lucid share ONE implementation (AGENTS.md invariant #13). A session is
// continuous voice-activity detection: each utterance is recorded, transcribed through /api/transcribe (the engine in
// Settings > Voice) and lands in the bar as you pause; a longer silence ends it, and a click ends it early. A live
// waveform chip and an elapsed clock show the mic hearing you. The timing brain is the tested pure state machine in
// dictation.ts. A transcript is ordinary user input, scanned on send like anything typed.
//
// One microphone, one session: starting dictation on another bar ends the running one first (its last utterance
// still lands in its own bar).

import { bridge } from "./bridge.ts";
import { clipToWav16kMono } from "./audio_clip.ts";
import { DICTATION_DEFAULTS, dictationTick, newDictation, pushWave, sttFailureMessage, waveClock, waveHeight, type DictationState } from "./dictation.ts";
import { modCombo } from "./platform.ts";
import { tipValue } from "./tip_text.ts";
import { showToast } from "./ui.ts";

/** One prompt bar's mic. The getters are read at every use, so a bar whose markup is rebuilt (a lane card) keeps
 *  working mid-session. */
export interface MicBar {
  /** The Dictate button: it wears `.recording` while the session runs. */
  button(): HTMLElement | null;
  /** The waveform chip (`waveChipHtml`): shown only while the session runs. */
  wave(): HTMLElement | null;
  /** A transcribed utterance for this bar. */
  onText(text: string): void;
  /** The session ended and its last utterance has landed. `bySilence`: the speaker went quiet (not a click). */
  onDone?(bySilence: boolean): void;
}

/** The waveform chip's markup, for a bar to place beside its mic (`attr` marks it, e.g. `data-fleet-wave`). */
export function waveChipHtml(attr: string): string {
  return `<div class="ct-wave" ${attr} hidden aria-hidden="true"><canvas></canvas><span class="ct-wave-time">0:00</span></div>`;
}

/** The Dictate button's tooltip (data-tip value), the same on every bar. */
export function micButtonTip(): string {
  return tipValue(`Dictate \u00b7 ${modCombo("D")}`, `Click (or ${modCombo("D")} in the box) for hands-free dictation - your words land as you pause, and it stops on a longer silence. Click again to stop early. (Settings \u2192 Voice sets the engine.)`);
}

/** Ctrl+D (Cmd+D on macOS): dictate into the focused bar. */
export function isDictateShortcut(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey" | "shiftKey">): boolean {
  return (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "d" || e.key === "D");
}

interface Session {
  bar: MicBar;
  stream: MediaStream; ctx: AudioContext; analyser: AnalyserNode;
  rec: MediaRecorder | null; chunks: Blob[]; mime: string;
  timer: number; state: DictationState; active: boolean;
  /** In-flight transcriptions: `onDone` waits for them. */
  pending: number;
  /** The session ended on silence (not a click); handed to `onDone` once, then cleared. */
  bySilence: boolean;
  done: boolean;
  data: Float32Array<ArrayBuffer>; // reused VAD frame buffer
  wave: number[]; waveCount: number; raf: number; startedAt: number; bucketAt: number; bucketPeak: number;
  /** One engine-failure toast per session (re-armed when the user starts local Whisper). */
  failWarned: boolean;
}

let session: Session | null = null;
let openVoiceSettings: () => void = () => { /* set by configureDictation */ };
const TICK_MS = 100;
const WAVE_BUCKET_MS = 90; // one waveform bar per bucket; about 4s of history across the composer's strip
const WAVE_CAP = 400; // ring-buffer bound; wider than any strip at 3px pitch (a lane's prompt box can be 1000px)
let waveColors = { voiced: "#e05a5a", quiet: "#8a93a5", grid: "rgba(255,255,255,.1)" };

/** The app's Settings > Voice opener, for the failure toast's button. */
export function configureDictation(o: { openVoiceSettings: () => void }): void {
  openVoiceSettings = o.openVoiceSettings;
}

/** The bar dictating now, or null. */
export function dictatingBar(): MicBar | null {
  return session?.bar ?? null;
}

function blobToBase64(blob: Blob): Promise<string> {
  const { promise, resolve, reject } = Promise.withResolvers<string>();
  const r = new FileReader();
  r.onerror = () => reject(new Error("read failed"));
  r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, "")); // strip the data: prefix
  r.readAsDataURL(blob);
  return promise;
}

/** RMS level (0..~1) of the current mic frame: drives voice-activity detection. */
function micRms(s: Session): number {
  s.analyser.getFloatTimeDomainData(s.data);
  let sum = 0;
  for (let i = 0; i < s.data.length; i++) { const v = s.data[i]!; sum += v * v; }
  return Math.sqrt(sum / s.data.length);
}

/** Show the chip and size its canvas (DPR-crisp). */
function showChip(chip: HTMLElement): void {
  const cv = chip.querySelector("canvas");
  if (!cv) return;
  chip.hidden = false;
  const dpr = window.devicePixelRatio || 1;
  cv.width = Math.max(1, Math.round(cv.clientWidth * dpr));
  cv.height = Math.max(1, Math.round(cv.clientHeight * dpr));
}

/** Show the chip, cache the theme's colors, and start the paint loop. */
function startWave(s: Session): void {
  const chip = s.bar.wave();
  if (chip) showChip(chip);
  const cs = getComputedStyle(document.documentElement);
  waveColors = {
    voiced: cs.getPropertyValue("--red").trim() || "#e05a5a",
    quiet: cs.getPropertyValue("--txt-3").trim() || "#8a93a5",
    grid: cs.getPropertyValue("--line-soft").trim() || "rgba(255,255,255,.1)",
  };
  s.raf = requestAnimationFrame(() => waveFrame(s));
}

/** Per frame: sample the mic, roll completed buckets into the history ring, repaint, tick the clock. */
function waveFrame(s: Session): void {
  if (!s.active) return;
  const now = performance.now();
  const level = micRms(s);
  s.bucketPeak = Math.max(s.bucketPeak, level);
  while (now - s.bucketAt >= WAVE_BUCKET_MS) {
    pushWave(s.wave, s.bucketPeak, WAVE_CAP);
    s.waveCount++; s.bucketAt += WAVE_BUCKET_MS; s.bucketPeak = level;
  }
  const chip = s.bar.wave();
  if (chip?.hidden) showChip(chip); // a bar whose markup was rebuilt mid-session (a lane card reopened)
  drawWave(s, chip?.querySelector("canvas") ?? null, now);
  const t = chip?.querySelector(".ct-wave-time");
  if (t) t.textContent = waveClock(now - s.startedAt);
  s.raf = requestAnimationFrame(() => waveFrame(s));
}

/** Paint the strip: history bars slide left as buckets age; the bucket in progress grows at the right edge. Bars at
 *  or above the VAD voice threshold use the recording red (what counts as speech); quieter bars are muted. Faint
 *  gridlines mark whole seconds. */
function drawWave(s: Session, cv: HTMLCanvasElement | null, now: number): void {
  const g = cv?.getContext("2d");
  if (!cv || !g) return;
  const dpr = window.devicePixelRatio || 1;
  const w = cv.width / dpr, h = cv.height / dpr;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  const pitch = 3, bw = 2; // 2px bar + 1px gap
  const frac = Math.min(1, (now - s.bucketAt) / WAVE_BUCKET_MS);
  const bar = (x: number, level: number, absIdx: number): void => {
    if ((absIdx * WAVE_BUCKET_MS) % 1000 < WAVE_BUCKET_MS) { g.fillStyle = waveColors.grid; g.fillRect(x, 0, 1, h); } // whole-second tick
    const bh = Math.max(2, waveHeight(level) * (h - 2));
    g.fillStyle = level >= DICTATION_DEFAULTS.voiceLevel ? waveColors.voiced : waveColors.quiet;
    g.fillRect(x, (h - bh) / 2, bw, bh);
  };
  bar(w - bw, s.bucketPeak, s.waveCount); // the live bucket, pinned to the right edge
  for (let j = 0; j < s.wave.length; j++) {
    const x = w - bw - (j + frac) * pitch;
    if (x < -bw) break;
    bar(x, s.wave[s.wave.length - 1 - j]!, s.waveCount - 1 - j);
  }
}

/** P-STT.4: one visible warning per session when an utterance transcribed to NOTHING because the engine failed
 *  (server down, missing key), with one-click recovery. Genuine silence stays silent. */
async function warnSttFailure(s: Session, r: { text: string; note: string } | null): Promise<void> {
  const msg = sttFailureMessage(r);
  if (!msg || s.failWarned) return;
  s.failWarned = true;
  const [v, ws] = await Promise.all([bridge.voiceSettings().catch(() => null), bridge.whisperStatus().catch(() => null)]);
  const actions: { label: string; kind?: "ok" | "danger"; run?: () => void }[] = [];
  if (v?.sttProvider !== "elevenlabs" && ws && !ws.running && ws.capable && ws.binAvailable) {
    actions.push({ label: "Start local Whisper", kind: "ok", run: () => { void startManagedWhisper(); } });
  }
  actions.push({ label: "Voice settings", run: () => { openVoiceSettings(); } });
  showToast({ tone: "warn", title: "Heard you, but nothing transcribed", desc: msg, actions, timeout: 12000 });
}

/** Start the managed offline Whisper from the failure toast (the Voice card's flow). Dictation keeps listening; once
 *  the server is up the next utterance lands normally. */
async function startManagedWhisper(): Promise<void> {
  showToast({ title: "Starting local Whisper\u2026", desc: "Downloading the model if needed and starting the offline server; dictation keeps listening meanwhile.", timeout: 4000 });
  const wr = await bridge.whisperStart(undefined).catch(() => null);
  if (wr?.ok) {
    if (session) session.failWarned = false; // re-arm: a later failure should warn again
    showToast({ tone: "ok", title: "Local Whisper is running", desc: "Speak again - your words will land in the prompt bar.", timeout: 4000 });
  } else showToast({ tone: "warn", title: "Couldn't start local Whisper", desc: wr?.reason || "See Settings \u2192 Voice.", timeout: 5000 });
}

/** Record ONE utterance; on stop, transcribe it and hand it to the bar, then (while the session is live) start the
 *  next utterance's recorder at once so no words are dropped between utterances. */
function startUtterance(s: Session): void {
  s.chunks = [];
  s.rec = new MediaRecorder(s.stream, s.mime ? { mimeType: s.mime } : undefined);
  s.rec.ondataavailable = (e) => { if (e.data.size) s.chunks.push(e.data); };
  s.rec.onstop = async () => {
    const type = s.rec?.mimeType || "audio/webm";
    const blob = new Blob(s.chunks, { type });
    s.rec = null;
    if (s.active) startUtterance(s); // keep listening for the next utterance right away
    if (blob.size < 1400) { finish(s); return; } // essentially silence: nothing to transcribe
    // whisper.cpp and OpenAI-compatible STT decode WAV, not MediaRecorder's WebM/Opus: transcode first. The raw blob
    // stays the fallback when decoding fails (the ElevenLabs cloud path accepts WebM).
    const wav = (await clipToWav16kMono(blob)) ?? blob;
    s.pending++;
    const r = await bridge.transcribe(await blobToBase64(wav), wav.type).catch(() => null);
    s.pending--;
    if (r?.text) s.bar.onText(r.text);
    else void warnSttFailure(s, r); // P-STT.4: a dead engine is VISIBLE, not a silent nothing
    finish(s);
  };
  s.rec.start();
}

/** The session is over and every utterance has landed: tell the bar, once. */
function finish(s: Session): void {
  if (s.done || s.active || s.pending > 0 || s.rec) return;
  s.done = true;
  s.bar.onDone?.(s.bySilence);
}

/** End the session: stop the ticker and the last recorder (its onstop transcribes the last utterance), release the
 *  mic, and clear the bar's mic UI. Idempotent. */
export async function stopDictation(): Promise<void> {
  const s = session;
  if (!s) return;
  session = null;
  s.active = false; // before stop(), so onstop does not restart the recorder
  clearInterval(s.timer);
  cancelAnimationFrame(s.raf);
  const chip = s.bar.wave();
  if (chip) {
    chip.hidden = true;
    const t = chip.querySelector(".ct-wave-time");
    if (t) t.textContent = "0:00";
  }
  s.bar.button()?.classList.remove("recording");
  try { if (s.rec && s.rec.state === "recording") s.rec.stop(); } catch { /* already stopped */ }
  finish(s); // ending BETWEEN utterances leaves no recorder whose onstop would finish it
  setTimeout(() => { s.stream.getTracks().forEach((t) => t.stop()); void s.ctx.close().catch(() => {}); }, 60);
}

/** Toggle dictation on `bar`: start hands-free live dictation (utterances land as you pause; a longer silence ends
 *  it), or end it when this bar is already dictating. Another bar's session ends first. `quiet` skips the
 *  "Listening" toast (the conversation loop opens the mic every turn; the waveform already says so). */
export async function toggleDictation(bar: MicBar, opts: { quiet?: boolean } = {}): Promise<void> {
  const running = session;
  if (running) {
    await stopDictation();
    if (running.bar === bar) return; // a click during this bar's session stops it
  }
  if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === "undefined" || typeof AudioContext === "undefined") {
    showToast({ tone: "warn", title: "No microphone", desc: "This environment can't capture audio.", timeout: 2600 });
    return;
  }
  let stream: MediaStream;
  // P-VOICE.3: echo cancellation is explicit: in conversation mode the mic opens while the speakers may still be
  // settling, and without it the agent's own voice feeds back in.
  try { stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true } }); }
  catch { showToast({ tone: "warn", title: "Microphone blocked", desc: "Allow microphone access to use voice input.", timeout: 2800 }); return; }
  if (session) { stream.getTracks().forEach((t) => t.stop()); return; } // another start won while the mic was asked for
  const ctx = new AudioContext();
  try { await ctx.resume(); } catch { /* best effort under the autoplay policy */ }
  const analyser = ctx.createAnalyser();
  analyser.fftSize = 1024;
  ctx.createMediaStreamSource(stream).connect(analyser);
  const mime = MediaRecorder.isTypeSupported("audio/webm") ? "audio/webm" : "";
  const t0 = performance.now();
  const s: Session = {
    bar, stream, ctx, analyser, data: new Float32Array(new ArrayBuffer(analyser.fftSize * Float32Array.BYTES_PER_ELEMENT)),
    rec: null, chunks: [], mime, timer: 0, state: newDictation(), active: true, pending: 0, bySilence: false, done: false,
    wave: [], waveCount: 0, raf: 0, startedAt: t0, bucketAt: t0, bucketPeak: 0, failWarned: false,
  };
  session = s;
  startUtterance(s);
  s.timer = window.setInterval(() => {
    if (session !== s || !s.active) return;
    const r = dictationTick(s.state, micRms(s), TICK_MS, DICTATION_DEFAULTS);
    s.state = r.state;
    if (r.action === "flush") { try { s.rec?.stop(); } catch { /* between utterances */ } } // onstop transcribes and restarts
    else if (r.action === "stop") { s.bySilence = true; void stopDictation(); } // a longer silence: "I'm done talking"
  }, TICK_MS);
  bar.button()?.classList.add("recording");
  startWave(s);
  if (!opts.quiet) showToast({ title: "Listening\u2026", desc: "Speak naturally - your words land as you pause. It stops on a longer silence, or click the mic to stop.", timeout: 2800 });
}
