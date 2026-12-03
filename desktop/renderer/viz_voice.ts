// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/viz_voice.ts - P-WORLDS.TALK1 (ADR-0708): the voice each Visualize figure speaks with in Talk.
//
// Persisted under VOICE_KEY as `{ pinned: { [nodeId]: { provider, voiceId } }, speak }`. A pin is the user's choice
// for one figure; without one (or when the pinned voice is not offered by the current engine) the figure gets an
// automatic voice that matches its look (feminine -> female, masculine -> male) when such voices exist, chosen by a
// stable hash of the node id so different agents tend to sound different and one agent always sounds the same.
// parseVoicePrefs keeps only what is valid (bad JSON, unknown engines, empty or oversized ids are dropped). Pure but
// for loadVoicePrefs and saveVoicePrefs; values are frozen, every change returns a new object.

import type { TtsProviderId } from "../../harness/voice/catalog.ts";

export const VOICE_KEY = "lucid.viz.voice.v1";
/** Pins kept at most; the least recently set go first. */
export const VOICE_PINS_MAX = 200;
const ID_MAX = 200;
const VOICE_ID_MAX = 120;

export type VoiceGender = "female" | "male";
export interface AgentVoice { provider: TtsProviderId; voiceId: string }
export interface VoicePrefs { pinned: Record<string, AgentVoice>; speak: boolean }

const isRec = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const isProvider = (v: unknown): v is TtsProviderId =>
  v === "elevenlabs" || v === "openai-tts" || v === "local-tts" || v === "dots-tts";
const isNodeId = (v: string): boolean => v.length > 0 && v.length <= ID_MAX;

function parseVoice(v: unknown): AgentVoice | null {
  if (!isRec(v) || !isProvider(v.provider)) return null;
  const voiceId = v.voiceId;
  if (typeof voiceId !== "string" || voiceId.length === 0 || voiceId.length > VOICE_ID_MAX) return null;
  return Object.freeze({ provider: v.provider, voiceId });
}

function freezePrefs(pinned: Record<string, AgentVoice>, speak: boolean): VoicePrefs {
  return Object.freeze({ pinned: Object.freeze(pinned), speak });
}

export function defaultVoicePrefs(): VoicePrefs {
  return freezePrefs({}, true);
}

/** Whatever was stored, as valid preferences. */
export function parseVoicePrefs(raw: unknown): VoicePrefs {
  if (!isRec(raw)) return defaultVoicePrefs();
  const pinned: Record<string, AgentVoice> = {};
  if (isRec(raw.pinned)) {
    const entries = Object.entries(raw.pinned).filter(([id]) => isNodeId(id));
    // Keep the most recently set (last) pins when over the cap.
    for (const [id, v] of entries.slice(Math.max(0, entries.length - VOICE_PINS_MAX))) {
      const voice = parseVoice(v);
      if (voice) pinned[id] = voice;
    }
  }
  return freezePrefs(pinned, typeof raw.speak === "boolean" ? raw.speak : true);
}

export function loadVoicePrefs(storage: Pick<Storage, "getItem">): VoicePrefs {
  try { return parseVoicePrefs(JSON.parse(storage.getItem(VOICE_KEY) ?? "null")); } catch { return defaultVoicePrefs(); }
}

export function saveVoicePrefs(storage: Pick<Storage, "setItem">, prefs: VoicePrefs): void {
  try { storage.setItem(VOICE_KEY, JSON.stringify(prefs)); } catch { /* still applies for this session */ }
}

/** The preferences with the node's voice pinned (null, or an invalid voice, clears it). A pin set last is kept longest. */
export function withVoice(prefs: VoicePrefs, nodeId: string, voice: AgentVoice | null): VoicePrefs {
  const pinned: Record<string, AgentVoice> = {};
  for (const [id, v] of Object.entries(prefs.pinned)) if (id !== nodeId) pinned[id] = v;
  const valid = voice ? parseVoice(voice) : null;
  if (valid && isNodeId(nodeId)) {
    const ids = Object.keys(pinned);
    for (const id of ids.slice(0, Math.max(0, ids.length - (VOICE_PINS_MAX - 1)))) delete pinned[id];
    pinned[nodeId] = valid;
  }
  return freezePrefs(pinned, prefs.speak);
}

export function withSpeak(prefs: VoicePrefs, speak: boolean): VoicePrefs {
  return freezePrefs({ ...prefs.pinned }, speak);
}

export interface VoiceOption { provider: TtsProviderId; voiceId: string; name: string; gender: VoiceGender | null; category?: string }

type VoiceInput = { voiceId: string; name: string; category?: string; labels?: Record<string, string>; gender?: string };

const asGender = (v: unknown): VoiceGender | null => {
  if (typeof v !== "string") return null;
  const g = v.trim().toLowerCase();
  return g === "female" || g === "male" ? g : null;
};

function voiceGender(provider: TtsProviderId, v: VoiceInput): VoiceGender | null {
  const own = asGender(v.gender);
  if (own) return own;
  const label = isRec(v.labels) ? asGender(v.labels.gender) : null;
  if (label) return label;
  if (provider === "local-tts") {
    const m = /^[ab]([fm])_/.exec(v.voiceId);
    if (m) return m[1] === "f" ? "female" : "male";
  }
  return null;
}

/** One engine's /api/voices list as options, each with its gender when known. */
export function voiceOptions(provider: TtsProviderId, voices: readonly VoiceInput[]): VoiceOption[] {
  const out: VoiceOption[] = [];
  const seen = new Set<string>();
  for (const v of voices) {
    if (!isRec(v) || typeof v.voiceId !== "string" || !v.voiceId || typeof v.name !== "string" || !v.name) continue;
    if (seen.has(v.voiceId)) continue;
    seen.add(v.voiceId);
    const opt: VoiceOption = { provider, voiceId: v.voiceId, name: v.name, gender: voiceGender(provider, v) };
    if (typeof v.category === "string") opt.category = v.category;
    out.push(opt);
  }
  return out;
}

export interface VoicePick { voice: VoiceOption; auto: boolean }

/** FNV-1a 32-bit hash of a string (UTF-16 code units), unsigned. */
function fnv1a(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** The voice a figure speaks with: its pin when that voice is among `options`, else an automatic pick that matches the
 *  figure's presentation (feminine -> female, masculine -> male) when such voices exist, else any; stable per nodeId. */
export function pickVoice(
  nodeId: string,
  presentation: "feminine" | "masculine" | "neutral" | null,
  prefs: VoicePrefs,
  options: readonly VoiceOption[],
): VoicePick | null {
  const pin = Object.prototype.hasOwnProperty.call(prefs.pinned, nodeId) ? prefs.pinned[nodeId] : undefined;
  if (pin) {
    const hit = options.find((o) => o.provider === pin.provider && o.voiceId === pin.voiceId);
    if (hit) return { voice: hit, auto: false };
  }
  const want: VoiceGender | null = presentation === "feminine" ? "female" : presentation === "masculine" ? "male" : null;
  const matching = want ? options.filter((o) => o.gender === want) : [];
  const candidates = matching.length > 0 ? matching : options;
  if (candidates.length === 0) return null;
  return { voice: candidates[fnv1a(nodeId) % candidates.length]!, auto: true };
}
