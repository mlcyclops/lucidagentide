// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_voice.ts - P-WORLDS.KG3 (ADR-0709): the Mini Lucid guide's voice in the Knowledge World.
//
// The same voice system Talk uses (P-WORLDS.TALK1, viz_voice.ts): the figure id "kgw-guide" gets the voice the user
// pinned for it, else an automatic one on the configured engine (else the first ready one) that matches the avatar's
// presentation. It speaks only when Read aloud is on (lucid.viz.voice.v1 `speak`, Talk's own switch) and an engine is
// ready; a new line cuts the one playing. Cloud engines bill per character and are refused under lockdown by
// /api/tts/speak itself.

import { bridge } from "./bridge.ts";
import { uiPrefs } from "./ui_prefs.ts";
import type { Presentation } from "./viz_cast.ts";
import { loadVoicePrefs, pickVoice, voiceOptions, type VoiceOption } from "./viz_voice.ts";
import type { TtsProviderId } from "../../harness/voice/catalog.ts";

export const GUIDE_VOICE_ID = "kgw-guide";

export interface KgwVoice {
  /** Speak `text` (cuts the line playing). No-op when Read aloud is off or no engine is ready. */
  say(text: string, presentation: Presentation | null): void;
  stop(): void;
}

export function createKgwVoice(): KgwVoice {
  let lists: Map<TtsProviderId, VoiceOption[]> | null = null;
  let engine: TtsProviderId | null = null;
  let loading: Promise<void> | null = null;
  let playing: { el: HTMLAudioElement; url: string } | null = null;
  let seq = 0;

  const load = (): Promise<void> => (loading ??= (async () => {
    const r = await bridge.voices().catch(() => null);
    lists = new Map();
    if (!r) return;
    const ready = r.engines.filter((e) => e.ready).map((e) => e.id as TtsProviderId);
    engine = ready.includes(r.provider as TtsProviderId) ? (r.provider as TtsProviderId) : (ready[0] ?? null);
    if (engine === r.provider) lists.set(engine, voiceOptions(engine, r.voices));
    else if (engine) { const o = await bridge.voices(engine).catch(() => null); if (o) lists.set(engine, voiceOptions(engine, o.voices)); }
    // a voice the user pinned for the guide, on another ready engine
    const pin = loadVoicePrefs(uiPrefs).pinned[GUIDE_VOICE_ID];
    if (pin && pin.provider !== engine && ready.includes(pin.provider)) { const o = await bridge.voices(pin.provider).catch(() => null); if (o) lists.set(pin.provider, voiceOptions(pin.provider, o.voices)); }
  })());

  const stop = (): void => {
    seq++;
    if (!playing) return;
    playing.el.pause();
    URL.revokeObjectURL(playing.url);
    playing = null;
  };

  return {
    say(text, presentation) {
      const prefs = loadVoicePrefs(uiPrefs);
      if (!prefs.speak || !text.trim()) return;
      stop();
      const my = seq;
      void load().then(async () => {
        if (my !== seq || !lists) return;
        const pin = prefs.pinned[GUIDE_VOICE_ID];
        const pinned = pin ? lists.get(pin.provider)?.find((v) => v.voiceId === pin.voiceId) : undefined;
        const voice = pinned ?? (engine ? pickVoice(GUIDE_VOICE_ID, presentation, prefs, lists.get(engine) ?? [])?.voice : undefined);
        if (!voice) return;
        const r = await bridge.speak(text.slice(0, 1200), voice.voiceId, voice.provider).catch(() => null);
        if (my !== seq || !r?.audioB64) return;
        const bin = atob(r.audioB64);
        const bytes = new Uint8Array(bin.length);
        for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        const url = URL.createObjectURL(new Blob([bytes], { type: r.mime || "audio/mpeg" }));
        const el = new Audio(url);
        playing = { el, url };
        el.addEventListener("ended", () => { if (playing?.el === el) stop(); });
        void el.play().catch(() => { if (playing?.el === el) stop(); });
      });
    },
    stop,
  };
}
