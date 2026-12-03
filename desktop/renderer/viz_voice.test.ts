// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/viz_voice.test.ts - P-WORLDS.TALK1 (ADR-0708): per-figure voice prefs parse tolerantly, pins win
// when offered, and the automatic pick matches the figure's look and is stable per node.

import { describe, expect, test } from "bun:test";
import { KOKORO_VOICES, OPENAI_VOICES } from "../../harness/voice/catalog.ts";
import {
  defaultVoicePrefs, loadVoicePrefs, parseVoicePrefs, pickVoice, saveVoicePrefs, VOICE_KEY, VOICE_PINS_MAX, voiceOptions,
  withSpeak, withVoice, type VoiceOption,
} from "./viz_voice.ts";

const memStore = (init?: Record<string, string>) => {
  const mem = new Map<string, string>(Object.entries(init ?? {}));
  return { mem, getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
};

const openai = voiceOptions("openai-tts", OPENAI_VOICES);
const kokoro = voiceOptions("local-tts", KOKORO_VOICES);

describe("parseVoicePrefs", () => {
  test("garbage is the default", () => {
    for (const raw of [null, undefined, 42, "x", [], { pinned: 5, speak: "yes" }]) {
      const p = parseVoicePrefs(raw);
      expect(p.speak).toBe(true);
      expect(p.pinned).toEqual({});
    }
  });
  test("drops bad pins and unknown providers", () => {
    const p = parseVoicePrefs({
      speak: false,
      pinned: {
        good: { provider: "openai-tts", voiceId: "nova" },
        badProv: { provider: "acme", voiceId: "x" },
        emptyId: { provider: "local-tts", voiceId: "" },
        longId: { provider: "local-tts", voiceId: "v".repeat(121) },
        notObj: "nova",
        ["k".repeat(201)]: { provider: "openai-tts", voiceId: "nova" },
      },
    });
    expect(p.speak).toBe(false);
    expect(p.pinned).toEqual({ good: { provider: "openai-tts", voiceId: "nova" } });
  });
  test("pins are bounded", () => {
    const pinned: Record<string, unknown> = {};
    for (let i = 0; i < VOICE_PINS_MAX + 20; i++) pinned[`n${i}`] = { provider: "openai-tts", voiceId: "nova" };
    const p = parseVoicePrefs({ pinned });
    expect(Object.keys(p.pinned).length).toBe(VOICE_PINS_MAX);
    expect(p.pinned[`n${VOICE_PINS_MAX + 19}`]).toBeDefined();
  });
  test("load and save round trip; bad JSON is the default", () => {
    const s = memStore();
    saveVoicePrefs(s, withVoice(defaultVoicePrefs(), "a", { provider: "local-tts", voiceId: "af_heart" }));
    expect(loadVoicePrefs(s).pinned.a).toEqual({ provider: "local-tts", voiceId: "af_heart" });
    expect(loadVoicePrefs(memStore({ [VOICE_KEY]: "{nope" }))).toEqual(defaultVoicePrefs());
  });
});

describe("withVoice / withSpeak", () => {
  test("set and clear", () => {
    const a = withVoice(defaultVoicePrefs(), "lane-1", { provider: "openai-tts", voiceId: "onyx" });
    expect(a.pinned["lane-1"]).toEqual({ provider: "openai-tts", voiceId: "onyx" });
    const b = withVoice(a, "lane-1", null);
    expect(b.pinned["lane-1"]).toBeUndefined();
    expect(a.pinned["lane-1"]).toBeDefined();
  });
  test("speak defaults true and toggles", () => {
    expect(defaultVoicePrefs().speak).toBe(true);
    const off = withSpeak(defaultVoicePrefs(), false);
    expect(off.speak).toBe(false);
    expect(withSpeak(off, true).speak).toBe(true);
  });
});

describe("voiceOptions", () => {
  test("ElevenLabs labels.gender is read case-insensitively", () => {
    const o = voiceOptions("elevenlabs", [
      { voiceId: "e1", name: "Rachel", labels: { gender: "Female" } },
      { voiceId: "e2", name: "Adam", labels: { gender: "MALE" } },
      { voiceId: "e3", name: "Other", labels: { gender: "nonbinary" } },
    ]);
    expect(o.map((v) => v.gender)).toEqual(["female", "male", null]);
  });
  test("Kokoro prefix gives the gender; dedupes and drops nameless", () => {
    const o = voiceOptions("local-tts", [
      { voiceId: "bf_x", name: "X" }, { voiceId: "am_y", name: "Y" }, { voiceId: "am_y", name: "Dup" },
      { voiceId: "", name: "Z" }, { voiceId: "q", name: "" },
    ]);
    expect(o.map((v) => [v.voiceId, v.gender])).toEqual([["bf_x", "female"], ["am_y", "male"]]);
  });
  test("dots-tts names stay ungendered", () => {
    expect(voiceOptions("dots-tts", [{ voiceId: "af_me", name: "af_me" }])[0]!.gender).toBeNull();
  });
});

describe("pickVoice", () => {
  test("pin honored", () => {
    const prefs = withVoice(defaultVoicePrefs(), "n", { provider: "openai-tts", voiceId: "onyx" });
    const pick = pickVoice("n", "feminine", prefs, openai);
    expect(pick?.auto).toBe(false);
    expect(pick?.voice.voiceId).toBe("onyx");
  });
  test("pin to a voice not offered falls back to auto", () => {
    const prefs = withVoice(defaultVoicePrefs(), "n", { provider: "elevenlabs", voiceId: "gone" });
    const pick = pickVoice("n", "feminine", prefs, openai);
    expect(pick?.auto).toBe(true);
    expect(pick?.voice.gender).toBe("female");
  });
  test("feminine picks female, masculine picks male", () => {
    for (const id of ["a", "b", "lane-7", "main", "sub:x"]) {
      expect(pickVoice(id, "feminine", defaultVoicePrefs(), kokoro)?.voice.gender).toBe("female");
      expect(pickVoice(id, "masculine", defaultVoicePrefs(), openai)?.voice.gender).toBe("male");
    }
  });
  test("no gendered voices -> any; empty -> null", () => {
    const plain: VoiceOption[] = voiceOptions("dots-tts", [{ voiceId: "v1", name: "v1" }, { voiceId: "v2", name: "v2" }]);
    expect(pickVoice("n", "feminine", defaultVoicePrefs(), plain)?.voice.provider).toBe("dots-tts");
    expect(pickVoice("n", null, defaultVoicePrefs(), [])).toBeNull();
  });
  test("stable for the same id, varied across ids", () => {
    const first = pickVoice("lane-42", "neutral", defaultVoicePrefs(), openai)?.voice.voiceId;
    expect(pickVoice("lane-42", "neutral", defaultVoicePrefs(), openai)?.voice.voiceId).toBe(first!);
    const ids = new Set(Array.from({ length: 20 }, (_, i) => pickVoice(`n${i}`, null, defaultVoicePrefs(), openai)?.voice.voiceId));
    expect(ids.size).toBeGreaterThan(1);
  });
});

describe("catalog genders", () => {
  test("every set gender is valid; Kokoro agrees with its prefix", () => {
    for (const v of [...OPENAI_VOICES, ...KOKORO_VOICES]) {
      if (v.gender !== undefined) expect(["female", "male"]).toContain(v.gender);
    }
    for (const v of KOKORO_VOICES) expect(v.gender).toBe(v.voiceId[1] === "f" ? "female" : "male");
  });
});
